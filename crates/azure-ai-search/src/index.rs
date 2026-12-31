//! The definition of an index.

use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_vectors::store::{Capabilities, SearchMode};
use agent_framework_vectors::{Definition, Element, FieldType, IndexKind, Metric};
use serde_json::{Value, json};

use crate::STORE;
use crate::field::{IndexField, metric};
use crate::version::{ApiVersion, Preview};

/// The parts of an index that a program can set, as the service names them.
const KNOWN: [&str; 15] = [
    "description",
    "scoringProfiles",
    "defaultScoringProfile",
    "corsOptions",
    "suggesters",
    "analyzers",
    "tokenizers",
    "tokenFilters",
    "charFilters",
    "normalizers",
    "encryptionKey",
    "similarity",
    "semantic",
    "@odata.etag",
    "vectorSearch",
];
/// These need a preview version.
const PREVIEW: [&str; 3] = [
    "permissionFilterOption",
    "purviewEnabled",
    "sharePointConnectorAppRegistration",
];

/// How a store makes its indexes, and if a name is an alias.
///
/// The parts have the form of the REST interface of the service. So everything that the service has can be set.
///
/// ```
/// use agent_framework_azure_ai_search::IndexOptions;
/// use serde_json::json;
///
/// let options = IndexOptions::new()
///     .part("semantic", json!({
///         "configurations": [{
///             "name": "words",
///             "prioritizedFields": { "prioritizedContentFields": [{ "fieldName": "body" }] },
///         }],
///     }));
/// ```
#[derive(Debug, Clone, Default, PartialEq)]
pub struct IndexOptions {
    parts: JsonMap,
    is_alias: bool,
}

impl IndexOptions {
    /// An index with only what the definition says.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the profiles, algorithms, vectorizers and compressions, as the part `vectorSearch` of the REST interface. Without it the
    /// store makes a profile and an algorithm for each vector field.
    #[must_use]
    pub fn vector_search(self, settings: impl Into<Value>) -> Self {
        self.part("vectorSearch", settings)
    }

    /// Sets another part of the index by its name in the REST interface, for example `semantic` or `scoringProfiles`. The definition
    /// makes `name` and `fields`.
    #[must_use]
    pub fn part(mut self, name: impl Into<String>, value: impl Into<Value>) -> Self {
        self.parts.insert(name.into(), value.into());
        self
    }

    /// The names of the collections are aliases of indexes that are there. The store reads and writes through them, but does not make or
    /// delete the index.
    #[must_use]
    pub fn alias(mut self) -> Self {
        self.is_alias = true;
        self
    }

    pub(crate) fn is_alias(&self) -> bool {
        self.is_alias
    }

    fn check(&self) -> Result<()> {
        for name in self.parts.keys().map(String::as_str) {
            if matches!(name, "name" | "fields") {
                return wrong("The index options cannot replace the name or the fields.");
            }
            if !KNOWN.contains(&name) && !PREVIEW.contains(&name) {
                return wrong(format!("Unknown part of an index: '{name}'."));
            }
        }
        Ok(())
    }

    fn needs_preview(&self) -> bool {
        PREVIEW.iter().any(|name| self.parts.contains_key(*name))
    }
}

fn wrong<T>(text: impl Into<String>) -> Result<T> {
    Err(Error::new(ErrorKind::InvalidValue, text))
}

pub(crate) fn capabilities() -> Capabilities {
    Capabilities::new(STORE)
        .key_types([FieldType::Text])
        .elements([
            Element::Float32,
            Element::Float16,
            Element::Int16,
            Element::Int8,
        ])
        .index_kinds([IndexKind::Default, IndexKind::Hnsw, IndexKind::Flat])
        .metrics([
            Metric::Default,
            Metric::CosineSimilarity,
            Metric::CosineDistance,
            Metric::DotProduct,
            Metric::EuclideanDistance,
        ])
        .search_modes([SearchMode::Vector, SearchMode::KeywordHybrid])
}

/// The fields of an index, checked against the service.
#[derive(Debug)]
pub(crate) struct Schema {
    pub(crate) fields: Vec<IndexField>,
}

impl Schema {
    pub(crate) fn new(
        definition: &Definition,
        options: &IndexOptions,
        version: &ApiVersion,
    ) -> Result<Self> {
        if definition.key().is_auto_generated() {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "Azure AI Search requires application-provided string keys.",
            ));
        }
        capabilities().check(definition)?;
        options.check()?;
        let fields = definition.fields().iter().map(IndexField::of);
        let fields = fields.collect::<Result<Vec<_>>>()?;
        if options.needs_preview() || fields.iter().any(|field| field.needs_preview) {
            version.require(Preview::PermissionSchema)?;
        }
        Ok(Self { fields })
    }

    pub(crate) fn field(&self, storage_name: &str) -> Option<&IndexField> {
        self.fields.iter().find(|field| field.name == storage_name)
    }

    /// The names that a read asks for.
    pub(crate) fn select(&self, include_vectors: bool) -> Result<String> {
        if include_vectors && self.fields.iter().any(|field| !field.is_retrievable) {
            return wrong("Azure AI Search gives only the vectors of retrievable fields.");
        }
        let fields = self.fields.iter();
        let fields = fields.filter(|field| include_vectors || field.number.is_none());
        let names: Vec<_> = fields.map(|field| field.name.as_str()).collect();
        Ok(names.join(","))
    }

    /// The index for the service.
    pub(crate) fn index(
        &self,
        name: &str,
        definition: &Definition,
        options: &IndexOptions,
    ) -> Result<Value> {
        let mut index = options.parts.clone();
        if !index.contains_key("vectorSearch") && definition.vectors().next().is_some() {
            index.insert("vectorSearch".to_owned(), default_search(definition)?);
        }
        if let Some(search) = index.get("vectorSearch") {
            let profiles = search.get("profiles").and_then(Value::as_array);
            let known: Vec<_> = profiles
                .into_iter()
                .flatten()
                .filter_map(|profile| profile.get("name")?.as_str())
                .collect();
            let wanted = self
                .fields
                .iter()
                .filter_map(|field| field.profile.as_ref());
            for profile in wanted {
                if !known.contains(&profile.as_str()) {
                    return wrong(format!("Missing vector search profile '{profile}'."));
                }
            }
        }
        let fields: Vec<_> = self.fields.iter().map(|field| &field.json).collect();
        index.insert("name".to_owned(), json!(name));
        index.insert("fields".to_owned(), json!(fields));
        Ok(index.into())
    }
}

/// One profile and one algorithm for each vector field.
fn default_search(definition: &Definition) -> Result<Value> {
    let (mut algorithms, mut profiles) = (Vec::new(), Vec::new());
    for (field, vector) in definition.vectors() {
        let name = field.storage_name();
        let algorithm = format!("{name}_algorithm");
        let settings = json!({ "metric": metric(&vector.metric)? });
        algorithms.push(match vector.index {
            IndexKind::Flat => json!({
                "name": algorithm,
                "kind": "exhaustiveKnn",
                "exhaustiveKnnParameters": settings,
            }),
            _ => json!({ "name": algorithm, "kind": "hnsw", "hnswParameters": settings }),
        });
        profiles.push(json!({ "name": format!("{name}_profile"), "algorithm": algorithm }));
    }
    Ok(json!({ "algorithms": algorithms, "profiles": profiles }))
}
