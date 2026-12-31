//! What a definition needs from the index.

use agent_framework_types::Result;
use agent_framework_vectors::store::Capabilities;
use agent_framework_vectors::{
    Definition, Element, Field, FieldType, IndexKind, Metric, VectorField,
};

use super::names::CollectionNames;
use super::{STORE, unsupported};
use crate::error::wrong;
use crate::index::{
    FieldKind, IndexField, SEPARATOR, Schema, Storage, Tag, VectorIndex, is_field_name,
};

/// Names for this crate itself.
const RESERVED: &str = "_af_";

pub(super) fn capabilities() -> Capabilities {
    Capabilities::new(STORE)
        .key_types([FieldType::Text])
        .auto_key_types([FieldType::Text])
        .elements([Element::Float32, Element::Float64])
        .index_kinds([IndexKind::Default, IndexKind::Flat, IndexKind::Hnsw])
        .metrics([
            Metric::Default,
            Metric::CosineDistance,
            Metric::EuclideanSquaredDistance,
            Metric::Other(INNER_PRODUCT.to_owned()),
        ])
}

/// One minus the dot product.
const INNER_PRODUCT: &str = "redis.ip";

/// The name that the server has for a metric.
pub(super) fn metric_of(metric: &Metric) -> &'static str {
    match metric {
        Metric::EuclideanSquaredDistance => "L2",
        Metric::Other(name) if name == INNER_PRODUCT => "IP",
        // `Capabilities::check` has refused the others.
        _ => "COSINE",
    }
}

pub(super) fn element_of(vector: &VectorField) -> &'static str {
    match vector.element {
        Element::Float64 => "FLOAT64",
        _ => "FLOAT32",
    }
}

/// True for a field that a filter can use.
pub(super) fn is_indexed(field: &Field) -> bool {
    field.is_key() || (field.as_vector().is_none() && field.is_indexed())
}

/// The index for a definition. Checks the definition.
pub(super) fn index_of(
    definition: &Definition,
    names: &CollectionNames,
    storage: Storage,
) -> Result<Schema> {
    capabilities().check(definition)?;
    let mut fields = Vec::new();
    for field in definition.fields() {
        let name = field.storage_name();
        if !is_field_name(name) || name.starts_with(RESERVED) {
            return wrong(
                "Redis storage names must be ASCII identifiers (up to 128 chars), excluding '_af_'.",
            );
        }
        if field.is_full_text_indexed() {
            return unsupported("The Redis store has no full-text or hybrid search.");
        }
        if !field.provider_options().is_empty() {
            return unsupported("The Redis store has no provider options for fields.");
        }
        let Some(kind) = kind_of(field)? else {
            continue;
        };
        fields.push(IndexField {
            name: name.to_owned(),
            path: match storage {
                Storage::Hash => name.to_owned(),
                Storage::Json => format!("$.{name}"),
            },
            kind,
        });
    }
    let schema = Schema {
        storage,
        prefix: names.prefix.clone(),
        fields,
    };
    Ok(schema.sorted())
}

/// `None` for a field that is only in the record.
fn kind_of(field: &Field) -> Result<Option<FieldKind>> {
    if let Some(vector) = field.as_vector() {
        return Ok(Some(FieldKind::Vector(VectorIndex {
            algorithm: match vector.index {
                IndexKind::Flat => "FLAT",
                _ => "HNSW",
            },
            element: element_of(vector),
            dimensions: vector.dimensions,
            metric: metric_of(&vector.metric),
        })));
    }
    let ty = field.ty().unwrap_or(&FieldType::Json);
    if let FieldType::Other(name) = ty {
        return unsupported(format!("Redis does not support data type '{name}'."));
    }
    if !is_indexed(field) {
        return Ok(None);
    }
    let tag = |is_sortable| {
        Ok(Some(FieldKind::Tag(Tag {
            separator: SEPARATOR.to_owned(),
            is_exact: true,
            finds_nothing: true,
            is_sortable,
        })))
    };
    match ty {
        FieldType::Text | FieldType::Bool => tag(true),
        FieldType::Integer | FieldType::Float => Ok(Some(FieldKind::Number)),
        FieldType::List(item) if matches!(**item, FieldType::Text | FieldType::Json) => tag(false),
        // A key without a type is a text.
        FieldType::Json if field.is_key() => tag(true),
        _ => unsupported(format!(
            "Redis cannot index field '{}' of type '{ty}'.",
            field.name()
        )),
    }
}
