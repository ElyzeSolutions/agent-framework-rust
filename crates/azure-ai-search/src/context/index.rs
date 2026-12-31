//! Finds the vector field of an index.

use agent_framework_core::telemetry::log_text;
use serde::Deserialize;
use serde_json::Value;
use tracing::{info, warn};

/// How a search uses vectors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum VectorField {
    /// It does not: it looks for words only.
    None,
    /// The service turns the question into a vector for this field.
    ByService(String),
    /// The client of the program does it.
    ByClient(String),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Index {
    fields: Vec<Field>,
    vector_search: Option<VectorSearch>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Field {
    name: String,
    dimensions: Option<u64>,
    vector_search_profile: Option<String>,
}

#[derive(Deserialize)]
struct VectorSearch {
    profiles: Option<Vec<Profile>>,
}

#[derive(Deserialize)]
struct Profile {
    name: String,
    vectorizer: Option<String>,
}

impl Index {
    /// True when the service has a model for the vectors of this field.
    fn has_vectorizer(&self, field: &Field) -> bool {
        let profiles = self.vector_search.as_ref();
        let mut profiles = profiles
            .and_then(|search| search.profiles.as_ref())
            .into_iter()
            .flatten();
        field.vector_search_profile.as_ref().is_some_and(|name| {
            let profile = profiles.find(|profile| profile.name == *name);
            let vectorizer = profile.and_then(|profile| profile.vectorizer.as_ref());
            vectorizer.is_some_and(|name| !name.is_empty())
        })
    }
}

/// Chooses the vector field from the definition of the index, when there is only one that fits.
pub(super) fn choose(index: Value, has_embedder: bool) -> VectorField {
    let index: Index = match serde_json::from_value(index) {
        Ok(index) => index,
        Err(error) => {
            warn!(error = %log_text(&error), "The definition of the search index cannot be read. The search uses words only.");
            return VectorField::None;
        }
    };
    let is_vector = |field: &&Field| field.dimensions.is_some_and(|count| count > 0);
    let vectors: Vec<_> = index.fields.iter().filter(is_vector).collect();
    let by_service: Vec<_> = vectors
        .iter()
        .copied()
        .filter(|field| index.has_vectorizer(field))
        .collect();
    let several = |fields: &[&Field]| {
        let fields: Vec<_> = fields.iter().map(|field| field.name.as_str()).collect();
        // Safe in a log: `fields` has the names of fields of the index.
        warn!(
            ?fields,
            "The search index has several vector fields. Name one. The search uses words only."
        );
        VectorField::None
    };
    match (by_service.as_slice(), vectors.as_slice()) {
        ([field], _) => VectorField::ByService(field.name.clone()),
        ([], []) => {
            info!("The search index has no vector field. The search uses words only.");
            VectorField::None
        }
        ([], [field]) if has_embedder => VectorField::ByClient(field.name.clone()),
        ([], [field]) => {
            warn!(
                field = field.name,
                "The service cannot make vectors for this field. Give an embedder. The search uses words only."
            );
            VectorField::None
        }
        ([], fields) | (fields, _) => several(fields),
    }
}
