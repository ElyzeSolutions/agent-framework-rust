//! Records as documents.

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_vectors::store::{StoredRecord, has_type, json_length};
use agent_framework_vectors::{Definition, Field, FieldType, Key, Vector};
use serde_json::Value;

use super::filter::is_exact;
use super::schema::Schema;
use super::{STORE, invalid, wrong};

const LONGEST_KEY: usize = 1023;
const LARGEST_DOCUMENT: usize = 2 * 1024 * 1024;
/// The service takes 128 levels. The reader of the answers takes 128 with the levels around the document.
const DEEPEST: usize = 120;

/// The rules of the service for the id of a document.
pub(super) fn check_key(key: &Key) -> Result<&str> {
    let Key::Text(key) = key else {
        return Err(Error::new(
            ErrorKind::InvalidType,
            "Cosmos item keys must be strings.",
        ));
    };
    if (1..=LONGEST_KEY).contains(&key.len()) && !key.contains(['/', '\\', '?', '#']) {
        return Ok(key);
    }
    wrong(
        "Cosmos item keys must contain 1-1023 UTF-8 bytes and cannot contain '/', '\\', '?', or '#'.",
    )
}

fn check_json(value: &Value, place: &dyn Fn() -> String, depth: usize) -> Result<()> {
    if depth > DEEPEST {
        return wrong(format!(
            "{} exceeds the maximum JSON nesting depth of {DEEPEST}.",
            place()
        ));
    }
    match value {
        Value::Number(number) if !is_exact(number) => wrong(format!(
            "{} must fit exactly in an IEEE 754 binary64 JSON number.",
            place()
        )),
        Value::Array(items) => items
            .iter()
            .try_for_each(|item| check_json(item, place, depth + 1)),
        Value::Object(map) => map
            .values()
            .try_for_each(|item| check_json(item, place, depth + 1)),
        _ => Ok(()),
    }
}

fn check_value(field: &Field, value: &Value, position: usize) -> Result<()> {
    let ty = field.ty().unwrap_or(&FieldType::Json);
    if !has_type(value, ty) {
        return Err(Error::new(
            ErrorKind::InvalidType,
            format!(
                "Cosmos field '{}' requires a value of declared type '{ty}'.",
                field.name()
            ),
        ));
    }
    let place = || format!("Field '{}' of record {position}", field.name());
    check_json(value, &place, 0)
}

/// The document of a record. `position` is its place in the batch, for a message.
pub(super) fn encode(
    record: &StoredRecord,
    position: usize,
    definition: &Definition,
    schema: &Schema,
) -> Result<JsonMap> {
    let mut document = JsonMap::new();
    for field in definition.fields() {
        let name = field.storage_name();
        if field.as_vector().is_some() {
            continue;
        }
        let value = record.values.get(name).unwrap_or(&Value::Null);
        check_value(field, value, position)?;
        document.insert(name.to_owned(), value.clone());
    }
    for place in &schema.vectors {
        let vector = record.vectors.get(&place.name);
        let vector = vector.map(|vector| place.range.encode(vector, STORE));
        document.insert(place.name.clone(), vector.transpose()?.unwrap_or_default());
    }
    if json_length(&document)? > LARGEST_DOCUMENT {
        return wrong(format!(
            "Cosmos record at position {position} exceeds the 2 MiB item limit."
        ));
    }
    Ok(document)
}

/// The record of a document. What the service or another program adds is left out. A field that is not there stays away: then the
/// framework says which one is missing.
pub(super) fn decode(
    document: Value,
    definition: &Definition,
    vectors: bool,
) -> Result<StoredRecord> {
    let Value::Object(mut document) = document else {
        return Err(invalid("Cosmos returned a document that is not an object."));
    };
    let mut record = StoredRecord::default();
    for field in definition.fields() {
        let name = field.storage_name();
        let Some(value) = document.remove(name) else {
            continue;
        };
        let Some(settings) = field.as_vector() else {
            record.values.insert(name.to_owned(), value);
            continue;
        };
        if !vectors {
            continue;
        }
        let vector = Vector::from_json(value, &settings.element).map_err(|error| {
            invalid(format!("Cosmos returned a wrong vector '{name}'.")).with_source(error)
        })?;
        if let Some(vector) = vector {
            record.vectors.insert(name.to_owned(), vector);
        }
    }
    Ok(record)
}
