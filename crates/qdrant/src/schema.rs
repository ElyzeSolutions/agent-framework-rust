//! What a definition means for Qdrant.

use agent_framework_types::{Error, ErrorKind, Result};
use agent_framework_vectors::store::Capabilities;
use agent_framework_vectors::{
    Definition, Element, Field, FieldKind, FieldType, IndexKind, Metric,
};
use serde_json::Value;

use crate::STORE;

const PAYLOAD_INDEX: &str = "qdrant.payload_index";

fn wrong<T>(text: impl Into<String>) -> Result<T> {
    Err(Error::new(ErrorKind::InvalidValue, text))
}

fn unsupported<T>(text: impl Into<String>) -> Result<T> {
    Err(Error::new(ErrorKind::Unsupported, text))
}

pub(crate) fn capabilities() -> Capabilities {
    Capabilities::new(STORE)
        .key_types([FieldType::Integer, FieldType::Text, FieldType::Uuid])
        .elements([Element::Float16, Element::Float32, Element::Float64])
        .index_kinds([IndexKind::Default, IndexKind::Hnsw, IndexKind::Flat])
        .metrics([
            Metric::Default,
            Metric::CosineSimilarity,
            Metric::DotProduct,
            Metric::EuclideanDistance,
            Metric::Manhattan,
        ])
}

/// The name of a metric in Qdrant.
pub(crate) fn distance(metric: &Metric) -> Result<&'static str> {
    Ok(match metric {
        Metric::Default | Metric::CosineSimilarity => "Cosine",
        Metric::DotProduct => "Dot",
        Metric::EuclideanDistance => "Euclid",
        Metric::Manhattan => "Manhattan",
        other => {
            return unsupported(format!(
                "Qdrant distance function '{other}' is not supported."
            ));
        }
    })
}

/// Checks what [`Capabilities`] cannot say.
pub(crate) fn check(definition: &Definition) -> Result<()> {
    if definition.key().is_auto_generated() {
        return unsupported(
            "Qdrant requires application-provided point IDs; it does not generate keys.",
        );
    }
    for field in definition.fields() {
        if let Some(name) = field
            .provider_options()
            .keys()
            .find(|name| *name != PAYLOAD_INDEX)
        {
            return unsupported(format!("Unsupported Qdrant field option '{name}'."));
        }
        if let FieldKind::Data { ty, .. } = field.kind() {
            let name = field.storage_name();
            if name.is_empty() || name.contains(['.', '[', ']', '"', '\\']) {
                return wrong("Qdrant payload storage names cannot contain JSON-path punctuation.");
            }
            if field.is_full_text_indexed() {
                return unsupported(
                    "Qdrant full-text indexes are not part of this dense-vector connector.",
                );
            }
            if !is_known(ty) {
                return unsupported(format!(
                    "Qdrant payload field type '{ty}' is not supported."
                ));
            }
            payload_index(field)?;
        } else if !field.provider_options().is_empty() {
            return wrong(format!("{PAYLOAD_INDEX} applies only to data fields."));
        }
    }
    Ok(())
}

fn is_known(ty: &FieldType) -> bool {
    use FieldType::{Bool, DateTime, Float, Integer, Json, List, Text, Uuid};
    match ty {
        List(item) => matches!(**item, Json | Text | Integer | Float | Bool),
        ty => matches!(ty, Json | Text | Integer | Float | Bool | DateTime | Uuid),
    }
}

/// The index that fits a type.
fn index_of(ty: &FieldType) -> Option<&'static str> {
    Some(match ty {
        FieldType::Text => "keyword",
        FieldType::Integer => "integer",
        FieldType::Float => "float",
        FieldType::Bool => "bool",
        FieldType::DateTime => "datetime",
        FieldType::Uuid => "uuid",
        // An index looks at each item of a list.
        FieldType::List(item) => return index_of(item),
        _ => return None,
    })
}

/// The index of a data field, when it needs one.
pub(crate) fn payload_index(field: &Field) -> Result<Option<&str>> {
    let expected = field.ty().and_then(index_of);
    let Some(chosen) = field.provider_options().get(PAYLOAD_INDEX) else {
        return match (field.is_indexed(), expected) {
            (false, _) => Ok(None),
            (true, Some(index)) => Ok(Some(index)),
            (true, None) => wrong(format!(
                "Indexed field '{}' requires a scalar type or a {PAYLOAD_INDEX} option.",
                field.name()
            )),
        };
    };
    let Some(chosen) = chosen.as_str() else {
        return wrong(format!("{PAYLOAD_INDEX} must be a text."));
    };
    if !["keyword", "integer", "float", "bool", "datetime", "uuid"].contains(&chosen) {
        return unsupported(
            "Qdrant supports keyword, integer, float, bool, datetime and uuid payload indexes here.",
        );
    }
    if expected.is_some_and(|expected| expected != chosen) {
        return wrong(format!(
            "Qdrant payload index for '{}' must match its declared type.",
            field.name()
        ));
    }
    Ok(Some(chosen))
}

/// Compares the vectors of a collection that is there with the definition. `config` is the part `config` of its description.
pub(crate) fn check_vectors(definition: &Definition, config: &Value) -> Result<()> {
    let vectors = config.pointer("/params/vectors").unwrap_or(&Value::Null);
    let is_unnamed = vectors.get("size").is_some_and(Value::is_u64);
    if is_unnamed {
        return wrong("QdrantCollection requires named vectors, not an unnamed-vector collection.");
    }
    for (field, settings) in definition.vectors() {
        let name = field.name();
        let mismatch = |what: &str| wrong(format!("Existing Qdrant vector '{name}' {what}."));
        let Some(vector) = vectors.get(field.storage_name()) else {
            return mismatch("does not match the collection definition");
        };
        let get = |key: &str| vector.get(key).filter(|value| !value.is_null());
        let size = u64::try_from(settings.dimensions).ok();
        let fits = get("size").and_then(Value::as_u64) == size
            && get("distance").and_then(Value::as_str) == Some(distance(&settings.metric)?)
            && get("multivector_config").is_none()
            && get("datatype").is_none_or(|datatype| datatype == "float32");
        if !fits {
            return mismatch("does not match the collection definition");
        }
        // Without links between the vectors there is no graph: the search compares all of them.
        let own = get("hnsw_config").and_then(|config| config.get("m")?.as_u64());
        let links = own.or_else(|| config.pointer("/hnsw_config/m")?.as_u64());
        match (&settings.index, links == Some(0)) {
            (IndexKind::Flat, false) => return mismatch("does not use a flat index"),
            (IndexKind::Hnsw, true) => return mismatch("does not use an HNSW index"),
            _ => {}
        }
    }
    Ok(())
}
