//! What a definition must look like, and its names in the documents.

use agent_framework_types::Result;
use agent_framework_vectors::store::Capabilities;
use agent_framework_vectors::{
    Definition, Element, Field, FieldType, IndexKind, Metric, read_options,
};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::{STORE, unsupported, wrong};

/// The name of the option of a vector field that holds the options of this store.
const OPTIONS: &str = "mongodb";
/// The key of each document.
pub(crate) const ID: &str = "_id";
/// The search puts the score here, beside the fields of the document.
pub(crate) const SCORE: &str = "__af_vector_search_score";
const MOST_DIMENSIONS: usize = 8192;

/// The options of a vector field. `null` is the same as no option.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct VectorOptions {
    index_name: Option<String>,
}

/// What the store knows about one vector field.
#[derive(Debug, Clone)]
pub(crate) struct VectorPlace {
    /// The name in the documents.
    pub(crate) name: String,
    /// The name of its index.
    pub(crate) index: String,
    pub(crate) similarity: &'static str,
    pub(crate) dimensions: usize,
}

pub(crate) fn object_id() -> FieldType {
    FieldType::Other("ObjectId".to_owned())
}

pub(crate) fn capabilities() -> Capabilities {
    Capabilities::new(STORE)
        .key_types([FieldType::Text, FieldType::Integer, object_id()])
        .auto_key_types([object_id()])
        .elements([Element::Float16, Element::Float32, Element::Float64])
        .index_kinds([IndexKind::Default, IndexKind::Hnsw])
        .metrics([
            Metric::Default,
            Metric::CosineSimilarity,
            Metric::CosineDistance,
            Metric::DotProduct,
            Metric::EuclideanDistance,
        ])
}

/// The name of a field in the documents.
pub(crate) fn name_of(field: &Field) -> &str {
    if field.is_key() {
        ID
    } else {
        field.storage_name()
    }
}

/// The types that a vector index can filter.
pub(crate) fn can_filter(ty: &FieldType) -> bool {
    use FieldType::{Bool, DateTime, Float, Integer, Text};
    matches!(ty, Text | Integer | Float | Bool | DateTime) || *ty == object_id()
}

/// The name of an index that the program did not name. It is the same as the one of the other versions of the framework.
pub(crate) fn default_index_name(collection: &str, field: &str) -> String {
    let digest = Sha256::digest(format!("{collection}\0{field}"));
    let digest = digest.iter().take(6).map(|byte| format!("{byte:02x}"));
    let digest: String = digest.collect();
    let is_plain = |letter: &char| letter.is_ascii_alphanumeric() || matches!(letter, '_' | '-');
    let plain = field.chars().take(32);
    let plain: String = plain
        .map(|letter| Some(letter).filter(is_plain).unwrap_or('_'))
        .collect();
    format!("af_{plain}_{digest}")
}

fn vector_place(collection: &str, field: &Field) -> Result<Option<VectorPlace>> {
    let Some(settings) = field.as_vector() else {
        return Ok(None);
    };
    let name = field.storage_name();
    if settings.dimensions > MOST_DIMENSIONS {
        return wrong(format!(
            "MongoDB vector dimensions must be between 1 and {MOST_DIMENSIONS}."
        ));
    }
    let options = match field.provider_options().get(OPTIONS) {
        None | Some(Value::Null) => VectorOptions::default(),
        Some(Value::Object(options)) => read_options(options)?,
        Some(_) => {
            return wrong(format!(
                "The option '{OPTIONS}' of a vector field must be an object."
            ));
        }
    };
    let index = match options.index_name {
        Some(index) if index.trim().is_empty() || index.contains('\0') => {
            return wrong("index_name must be a non-empty string without NUL characters.");
        }
        Some(index) => index,
        None => default_index_name(collection, name),
    };
    let similarity = match settings.metric {
        Metric::DotProduct => "dotProduct",
        Metric::EuclideanDistance => "euclidean",
        // The capabilities let no other metric through.
        _ => "cosine",
    };
    Ok(Some(VectorPlace {
        name: name.to_owned(),
        index,
        similarity,
        dimensions: settings.dimensions,
    }))
}

/// Checks a definition and gives its vector fields.
pub(crate) fn check(collection: &str, definition: &Definition) -> Result<Vec<VectorPlace>> {
    capabilities().check(definition)?;
    if definition.key().is_auto_generated() && *definition.key_type() != object_id() {
        return unsupported("MongoDB makes only keys of the type ObjectId.");
    }
    let mut places: Vec<VectorPlace> = Vec::new();
    for field in definition.fields() {
        let name = field.storage_name();
        if name.is_empty() || name.contains(['\0', '.']) || name.starts_with('$') || name == SCORE {
            return wrong(
                "MongoDB storage names must be top-level names without NUL, dots, '$' prefixes, or reserved names.",
            );
        }
        if !field.is_key() && name == ID {
            return wrong("MongoDB reserves storage name '_id' for the key field.");
        }
        if let Some(place) = vector_place(collection, field)? {
            if places.iter().any(|known| known.index == place.index) {
                return wrong(format!(
                    "MongoDB vector index names must be unique: {}.",
                    place.index
                ));
            }
            places.push(place);
            continue;
        }
        if field.provider_options().contains_key(OPTIONS) {
            return unsupported("MongoDB has options only for vector fields.");
        }
        if field.is_full_text_indexed() {
            return unsupported(
                "MongoDB Search text indexes and keyword-hybrid search are not supported.",
            );
        }
        let ty = field.ty().unwrap_or(&FieldType::Json);
        if !field.is_key() && field.is_indexed() && !can_filter(ty) {
            return unsupported(format!(
                "MongoDB vector filter indexes do not support declared type '{ty}'."
            ));
        }
    }
    Ok(places)
}
