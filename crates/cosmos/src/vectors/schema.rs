//! The policies of a container for a definition.

use std::collections::BTreeSet;

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_vectors::store::{Capabilities, NumberRange};
use agent_framework_vectors::{
    Definition, Element, Field, FieldType, IndexKind, Metric, VectorField, read_options,
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::names::{is_plain, policy_path};
use super::{STORE, unsupported, wrong};
use crate::ContainerSpec;

/// The name of the option of a vector field that holds the options of this store.
const OPTIONS: &str = "azure_cosmos";
/// The service has the key of a document only here.
pub(super) const ID: &str = "id";
/// A vector longer than this does not fit an index entry.
const LONGEST_FLAT: usize = 505;
const LONGEST: usize = 4096;

/// The options of a vector field. `null` is the same as no option.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct VectorOptions {
    data_type: Option<String>,
    quantizer_type: Option<String>,
    quantization_byte_size: Option<usize>,
    indexing_search_list_size: Option<usize>,
}

/// How the service measures the distance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Distance {
    Cosine,
    DotProduct,
    Euclidean,
}

impl Distance {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Cosine => "cosine",
            Self::DotProduct => "dotproduct",
            Self::Euclidean => "euclidean",
        }
    }
}

/// The index of a vector field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Index {
    Flat,
    QuantizedFlat,
    DiskAnn,
}

impl Index {
    fn as_str(self) -> &'static str {
        match self {
            Self::Flat => "flat",
            Self::QuantizedFlat => "quantizedFlat",
            Self::DiskAnn => "diskANN",
        }
    }
}

/// What the store knows about one vector field.
#[derive(Debug, Clone)]
pub(super) struct VectorPlace {
    /// The name in the documents.
    pub(super) name: String,
    pub(super) range: NumberRange,
    pub(super) distance: Distance,
    pub(super) index: Index,
}

/// What a container must look like for a definition.
#[derive(Debug, Clone)]
pub(super) struct Schema {
    pub(super) vector_policy: Value,
    pub(super) indexing_policy: Value,
    pub(super) vectors: Vec<VectorPlace>,
    /// The paths that the policy must not leave out.
    pub(super) indexed_paths: BTreeSet<String>,
}

pub(super) fn capabilities() -> Capabilities {
    Capabilities::new(STORE)
        .key_types([FieldType::Text])
        .elements([Element::Float32, Element::Int8, Element::Uint8])
        .index_kinds([
            IndexKind::Default,
            IndexKind::Flat,
            IndexKind::QuantizedFlat,
            IndexKind::DiskAnn,
        ])
        .metrics([
            Metric::Default,
            Metric::CosineSimilarity,
            Metric::DotProduct,
            Metric::EuclideanDistance,
        ])
}

fn between(name: &str, value: usize, smallest: usize, biggest: usize) -> Result<()> {
    if (smallest..=biggest).contains(&value) {
        return Ok(());
    }
    wrong(format!(
        "{name} must be an integer between {smallest} and {biggest}."
    ))
}

/// The entries of one vector field for both policies.
fn vector(field: &Field, settings: &VectorField) -> Result<(VectorPlace, Value, Value)> {
    let name = field.storage_name();
    if !is_plain(name) {
        return wrong("Cosmos vector storage names must be top-level ASCII identifiers.");
    }
    let options = match field.provider_options().get(OPTIONS) {
        None | Some(Value::Null) => VectorOptions::default(),
        Some(Value::Object(options)) => read_options(options)?,
        Some(_) => {
            return Err(Error::new(
                ErrorKind::InvalidType,
                format!("The option '{OPTIONS}' of a vector field must be an object."),
            ));
        }
    };
    let element = settings.element.as_str();
    let (data_type, range) = match options.data_type.as_deref().unwrap_or(element) {
        "float" | "float32" => ("float32", NumberRange::FLOAT32),
        "int8" => ("int8", NumberRange::INT8),
        "uint8" => ("uint8", NumberRange::UINT8),
        _ => {
            return unsupported(format!(
                "Cosmos vector field '{}' requires float32, int8, or uint8 elements.",
                field.name()
            ));
        }
    };
    let distance = match settings.metric {
        Metric::Default | Metric::CosineSimilarity => Distance::Cosine,
        Metric::DotProduct => Distance::DotProduct,
        Metric::EuclideanDistance => Distance::Euclidean,
        ref other => return unsupported(format!("Unsupported Cosmos vector distance '{other}'.")),
    };
    let index = match settings.index {
        IndexKind::Default | IndexKind::QuantizedFlat => Index::QuantizedFlat,
        IndexKind::Flat => Index::Flat,
        IndexKind::DiskAnn => Index::DiskAnn,
        ref other => {
            return unsupported(format!("Unsupported Cosmos vector index kind '{other}'."));
        }
    };
    let dimensions = settings.dimensions;
    let longest = if index == Index::Flat {
        LONGEST_FLAT
    } else {
        LONGEST
    };
    if dimensions > longest {
        return wrong(format!(
            "Cosmos {} vector field '{}' supports at most {longest} dimensions.",
            index.as_str(),
            field.name()
        ));
    }
    let path = policy_path(name, "");
    let mut entry = JsonMap::from_iter([
        ("path".to_owned(), json!(path)),
        ("type".to_owned(), json!(index.as_str())),
    ]);
    let not_flat = |name: &str| match index {
        Index::Flat => wrong(format!(
            "{name} is only supported by quantizedFlat and diskANN indexes."
        )),
        _ => Ok(()),
    };
    if let Some(quantizer) = options.quantizer_type {
        not_flat("quantizer_type")?;
        if !matches!(quantizer.as_str(), "product" | "spherical") {
            return wrong("quantizer_type must be 'product' or 'spherical'.");
        }
        entry.insert("quantizerType".to_owned(), json!(quantizer));
    }
    if let Some(size) = options.quantization_byte_size {
        not_flat("quantization_byte_size")?;
        between("quantization_byte_size", size, 4, dimensions.min(512))?;
        entry.insert("quantizationByteSize".to_owned(), json!(size));
    }
    if let Some(size) = options.indexing_search_list_size {
        if index != Index::DiskAnn {
            return wrong("indexing_search_list_size is only supported by diskANN indexes.");
        }
        between("indexing_search_list_size", size, 25, 500)?;
        entry.insert("indexingSearchListSize".to_owned(), json!(size));
    }
    let embedding = json!({
        "path": path,
        "dataType": data_type,
        "distanceFunction": distance.as_str(),
        "dimensions": dimensions,
    });
    let place = VectorPlace {
        name: name.to_owned(),
        range,
        distance,
        index,
    };
    Ok((place, embedding, entry.into()))
}

impl Schema {
    /// Checks a definition and makes the policies.
    pub(super) fn new(definition: &Definition) -> Result<Self> {
        if definition.key().storage_name() != ID {
            return wrong("Cosmos vector collections require the key storage name 'id'.");
        }
        capabilities().check(definition)?;
        let mut excluded = vec![json!({ "path": "/_etag/?" })];
        let mut indexed_paths = BTreeSet::new();
        let (mut embeddings, mut indexes, mut vectors) = (Vec::new(), Vec::new(), Vec::new());
        for field in definition.fields() {
            let name = field.storage_name();
            if let Some(settings) = field.as_vector() {
                let (place, embedding, index) = vector(field, settings)?;
                embeddings.push(embedding);
                indexes.push(index);
                vectors.push(place);
                excluded.push(json!({ "path": policy_path(name, "/*") }));
                continue;
            }
            // It refuses a name that no query can have.
            super::names::access(name)?;
            if field.provider_options().contains_key(OPTIONS) {
                return wrong("azure_cosmos field options are supported only on vector fields.");
            }
            if field.is_full_text_indexed() {
                return unsupported("The Cosmos store has no full-text or hybrid search.");
            }
            if field.is_key() {
                continue;
            }
            if field.is_indexed() {
                indexed_paths.insert(policy_path(name, "/*"));
                indexed_paths.insert(policy_path(name, "/?"));
            } else {
                excluded.push(json!({ "path": policy_path(name, "/*") }));
            }
        }
        if vectors.is_empty() {
            return wrong("Cosmos vector collections require at least one vector field.");
        }
        Ok(Self {
            vector_policy: json!({ "vectorEmbeddings": embeddings }),
            indexing_policy: json!({
                "indexingMode": "consistent",
                "automatic": true,
                "includedPaths": [{ "path": "/*" }],
                "excludedPaths": excluded,
                "vectorIndexes": indexes,
            }),
            vectors,
            indexed_paths,
        })
    }

    /// The container to create.
    pub(super) fn container(&self, name: &str) -> ContainerSpec {
        let mut spec = ContainerSpec::new(name, &["/id"]);
        spec.properties = JsonMap::from_iter([
            (
                "vectorEmbeddingPolicy".to_owned(),
                self.vector_policy.clone(),
            ),
            ("indexingPolicy".to_owned(), self.indexing_policy.clone()),
        ]);
        spec
    }

    /// The vector field with this name in the documents.
    pub(super) fn vector(&self, name: &str) -> Option<&VectorPlace> {
        self.vectors.iter().find(|place| place.name == name)
    }
}
