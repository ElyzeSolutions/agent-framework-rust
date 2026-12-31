//! Records as points.

use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_vectors::store::StoredRecord;
use agent_framework_vectors::{Definition, Field, FieldType, Key, Vector};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::client::{invalid, take};

fn error(kind: ErrorKind, text: impl Into<String>) -> Error {
    Error::new(kind, text)
}

/// The id of a point: a whole number that is not negative, or a UUID.
pub(crate) fn id(key: &Key) -> Result<Value> {
    match key {
        Key::Integer(number) if *number >= 0 => Ok(json!(number)),
        Key::Integer(_) => Err(error(
            ErrorKind::InvalidValue,
            "Qdrant integer keys must be unsigned 64-bit integers.",
        )),
        Key::Uuid(uuid) => Ok(json!(uuid.to_string())),
        Key::Text(text) => {
            let uuid = Uuid::parse_str(text).map_err(|source| {
                error(
                    ErrorKind::InvalidValue,
                    "Qdrant string keys must be UUIDs; arbitrary strings are not supported.",
                )
                .with_source(source)
            })?;
            Ok(json!(uuid.to_string()))
        }
        _ => Err(error(
            ErrorKind::InvalidType,
            "Qdrant keys must be unsigned 64-bit integers or UUIDs.",
        )),
    }
}

/// The point of a record. It checks everything, so that a mistake in one record writes nothing.
pub(crate) fn encode(record: &StoredRecord, definition: &Definition) -> Result<Value> {
    let key = record.key(definition)?.ok_or_else(|| {
        error(
            ErrorKind::InvalidValue,
            "Qdrant requires application-provided point IDs; it does not generate keys.",
        )
    })?;
    let mut payload = JsonMap::new();
    for field in definition.data() {
        let name = field.storage_name();
        let value = record.values.get(name).unwrap_or(&Value::Null);
        payload.insert(name.to_owned(), encode_value(field, value)?);
    }
    let mut vectors = JsonMap::new();
    for (field, _) in definition.vectors() {
        if let Some(vector) = record.vectors.get(field.storage_name()) {
            vectors.insert(
                field.storage_name().to_owned(),
                encode_vector(vector, field)?,
            );
        }
    }
    Ok(json!({ "id": id(&key)?, "payload": payload, "vector": vectors }))
}

fn encode_value(field: &Field, value: &Value) -> Result<Value> {
    check_numbers(value)?;
    let ty = field.ty().unwrap_or(&FieldType::Json);
    let fits = match ty {
        _ if value.is_null() => true,
        FieldType::Json => true,
        FieldType::Integer => value.is_i64(),
        FieldType::Float => value.is_number(),
        FieldType::Bool => value.is_boolean(),
        FieldType::List(_) => value.is_array(),
        // The server keeps the text. In one form only, so that a filter finds it.
        FieldType::Uuid => {
            let uuid = value.as_str().and_then(|text| Uuid::parse_str(text).ok());
            if let Some(uuid) = uuid {
                return Ok(json!(uuid.to_string()));
            }
            false
        }
        _ => value.is_string(),
    };
    if fits {
        return Ok(value.clone());
    }
    let text = format!(
        "Qdrant payload field '{}' must have declared type '{ty}'.",
        field.name()
    );
    Err(error(ErrorKind::InvalidType, text))
}

/// Qdrant keeps a bigger number as a float and loses digits.
fn check_numbers(value: &Value) -> Result<()> {
    match value {
        Value::Number(number) if number.is_u64() && !number.is_i64() => Err(error(
            ErrorKind::InvalidValue,
            "Qdrant integer payloads must be signed 64-bit integers.",
        )),
        Value::Array(items) => items.iter().try_for_each(check_numbers),
        Value::Object(map) => map.values().try_for_each(check_numbers),
        _ => Ok(()),
    }
}

/// A list of numbers that a 32 bit float can hold.
pub(crate) fn encode_vector(vector: &Vector, field: &Field) -> Result<Value> {
    let name = field.name();
    let Some(numbers) = vector.to_f64() else {
        let text = format!(
            "Qdrant vector '{name}' must be a dense numeric sequence; sparse and binary vectors are unsupported."
        );
        return Err(error(ErrorKind::InvalidType, text));
    };
    if numbers
        .iter()
        .any(|number| number.is_nan() || number.abs() > f64::from(f32::MAX))
    {
        let text = format!("Qdrant vector '{name}' must contain finite float32 values.");
        return Err(error(ErrorKind::InvalidValue, text));
    }
    Ok(vector.to_json())
}

/// The record of a point. A payload field that is not there stays away: then the framework says which one is missing.
pub(crate) fn decode(mut point: Value, definition: &Definition) -> Result<StoredRecord> {
    let mut record = StoredRecord::default();
    if let Value::Object(payload) = take(&mut point, "payload") {
        record.values = payload;
    }
    let key = take(&mut point, "id");
    if key.is_null() {
        return Err(invalid("has a point without an id").into());
    }
    let key_name = definition.key().storage_name().to_owned();
    record.values.insert(key_name, key);
    match take(&mut point, "vector") {
        Value::Null => {}
        Value::Object(mut vectors) => {
            for (field, _) in definition.vectors() {
                let name = field.storage_name();
                let vector = vectors.remove(name).unwrap_or_default();
                let vector = Vector::from_json(vector, &agent_framework_vectors::Element::Float32);
                let vector = vector.map_err(|error| {
                    invalid(&format!("has a wrong vector '{name}'")).with_source(error)
                })?;
                if let Some(vector) = vector {
                    record.vectors.insert(name.to_owned(), vector);
                }
            }
        }
        // An empty list stands for "no vector" on some versions of the server.
        Value::Array(items) if items.is_empty() => {}
        _ => return Err(invalid("has no named vectors").into()),
    }
    Ok(record)
}
