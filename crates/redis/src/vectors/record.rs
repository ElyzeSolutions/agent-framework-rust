//! Records in the form of the server.

use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_vectors::store::{StoredRecord, has_type};
use agent_framework_vectors::{Definition, Element, Field, FieldType, Vector, VectorField};
use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use redis::from_redis_value_ref;
use serde_json::{Number, Value};

use super::schema::{element_of, is_indexed, metric_of};
use super::{invalid, unsupported};
use crate::error::{Failure, wrong};
use crate::index::{SEPARATOR, Storage};

/// The server cannot find longer texts.
const LONGEST_TAG: usize = 4096;
/// The index has numbers of 64 bits with a fraction. They hold each whole number up to this one.
const BIGGEST_INTEGER: u64 = 1 << 53;
/// The server refuses a document that is deeper than 127, and then a part of the batch would be there.
const DEEPEST: usize = 120;

/// A record on its way to the server.
#[derive(Debug, PartialEq)]
pub(super) enum Encoded {
    /// The entries of a hash.
    Hash(Vec<(String, Vec<u8>)>),
    /// The text of a JSON document.
    Json(String),
}

/// A number that the index can hold without a change.
pub(super) fn indexed_number(number: &Number) -> Result<f64> {
    let is_exact = number
        .as_i64()
        .map(i64::unsigned_abs)
        .or(number.as_u64())
        .is_none_or(|size| size <= BIGGEST_INTEGER);
    match number.as_f64().filter(|_| is_exact) {
        Some(number) if number.is_finite() => Ok(number),
        _ => {
            wrong("Redis indexed numbers must be finite; integers must be within [-2**53, 2**53].")
        }
    }
}

/// True for a text that the index holds without a change.
pub(super) fn is_tag(text: &str) -> bool {
    text.len() <= LONGEST_TAG && text.trim().len() == text.len() && !text.contains(['\0', '\u{1f}'])
}

fn check_tag(text: &str, field: &Field) -> Result<()> {
    if is_tag(text) {
        return Ok(());
    }
    wrong(format!(
        "The indexed text of the field '{}' cannot have surrounding whitespace, NUL, or the separator U+001F, and not more than {LONGEST_TAG} UTF-8 bytes.",
        field.name()
    ))
}

fn wrong_type(field: &Field, needs: &str) -> Error {
    let text = format!("Redis field '{}' requires {needs}.", field.name());
    Error::new(ErrorKind::InvalidType, text)
}

fn no_null<T>(field: &Field) -> Result<T> {
    unsupported(format!(
        "Redis HASH has no native null value, and the field '{}' is null; use JSON storage for nullable fields.",
        field.name()
    ))
}

/// Checks a record and gives it the form of the server.
pub(super) fn encode(
    record: &StoredRecord,
    definition: &Definition,
    storage: Storage,
) -> Result<Encoded> {
    let mut entries = Vec::new();
    let mut document = JsonMap::new();
    for field in definition.fields() {
        let name = field.storage_name().to_owned();
        if let Some(settings) = field.as_vector() {
            match (record.vectors.get(&name), storage) {
                (None, Storage::Hash) => return no_null(field),
                (None, Storage::Json) => {
                    document.insert(name, Value::Null);
                }
                (Some(vector), Storage::Hash) => {
                    entries.push((name, vector_bytes(vector, field, settings)?));
                }
                (Some(vector), Storage::Json) => {
                    let numbers = numbers(vector, field, settings)?;
                    document.insert(name, numbers.into_iter().map(Value::from).collect());
                }
            }
            continue;
        }
        let value = record.values.get(&name).unwrap_or(&Value::Null);
        check_value(value, field)?;
        match storage {
            Storage::Hash => entries.push((name, hash_value(value, field)?)),
            Storage::Json => {
                document.insert(name, value.clone());
            }
        }
    }
    Ok(match storage {
        Storage::Hash => Encoded::Hash(entries),
        Storage::Json => Encoded::Json(Value::Object(document).to_string()),
    })
}

fn check_value(value: &Value, field: &Field) -> Result<()> {
    let ty = field.ty().unwrap_or(&FieldType::Json);
    if !has_type(value, ty) {
        return Err(wrong_type(field, &format!("values of the type '{ty}'")));
    }
    if !is_flat_enough(value, DEEPEST) {
        return wrong(format!(
            "The value of the field '{}' has more than {DEEPEST} levels.",
            field.name()
        ));
    }
    if !is_indexed(field) {
        return Ok(());
    }
    match value {
        Value::String(text) => check_tag(text, field),
        Value::Number(number) => indexed_number(number).map(drop),
        Value::Array(items) => items.iter().try_for_each(|item| {
            let text = item.as_str();
            check_tag(
                text.ok_or_else(|| wrong_type(field, "a list of texts"))?,
                field,
            )
        }),
        _ => Ok(()),
    }
}

fn is_flat_enough(value: &Value, levels: usize) -> bool {
    let Some(rest) = levels.checked_sub(1) else {
        return !value.is_array() && !value.is_object();
    };
    match value {
        Value::Array(items) => items.iter().all(|item| is_flat_enough(item, rest)),
        Value::Object(map) => map.values().all(|item| is_flat_enough(item, rest)),
        _ => true,
    }
}

fn hash_value(value: &Value, field: &Field) -> Result<Vec<u8>> {
    let ty = field.ty().unwrap_or(&FieldType::Json);
    let text = match value {
        Value::Null => return no_null(field),
        Value::String(text) if *ty == FieldType::Bytes => {
            return BASE64_STANDARD
                .decode(text)
                .map_err(|error| wrong_type(field, "bytes as a base64 text").with_source(error));
        }
        // A key without a type is a text.
        Value::String(text) if *ty != FieldType::Json || field.is_key() => text.clone(),
        Value::Array(items) if is_indexed(field) => {
            let items: Vec<_> = items.iter().filter_map(Value::as_str).collect();
            if items.is_empty() || items.contains(&"") {
                return unsupported(format!(
                    "Redis HASH TAG arrays cannot preserve empty arrays or empty elements, and the field '{}' has one; use JSON storage.",
                    field.name()
                ));
            }
            items.join(SEPARATOR)
        }
        // Numbers, `true` and `false` have the same form as in JSON.
        value => value.to_string(),
    };
    Ok(text.into_bytes())
}

/// The numbers of a vector with the size and the type of its field.
fn numbers(vector: &Vector, field: &Field, settings: &VectorField) -> Result<Vec<f64>> {
    let name = field.name();
    let numbers = match settings.element {
        Element::Float64 => vector.to_f64(),
        _ => vector
            .to_f32()
            .map(|numbers| numbers.into_iter().map(f64::from).collect()),
    };
    let not_finite = || {
        wrong(format!(
            "Vector '{name}' must contain only finite values representable in its datatype."
        ))
    };
    let Some(numbers) = numbers else {
        return match vector.dense_len() {
            // It has numbers, and one is too large.
            Some(_) => not_finite(),
            None => Err(wrong_type(field, "a vector of numbers")),
        };
    };
    if numbers.len() != settings.dimensions {
        return wrong(format!(
            "Vector '{name}' must contain exactly {} dimensions.",
            settings.dimensions
        ));
    }
    if !numbers.iter().all(|number| number.is_finite()) {
        return not_finite();
    }
    if metric_of(&settings.metric) == "COSINE" && numbers.iter().all(|number| *number == 0.0) {
        return wrong(format!(
            "Cosine vector '{name}' must have a nonzero magnitude."
        ));
    }
    Ok(numbers)
}

/// The bytes of a vector, the form of a hash and of a search.
pub(super) fn vector_bytes(
    vector: &Vector,
    field: &Field,
    settings: &VectorField,
) -> Result<Vec<u8>> {
    let numbers = numbers(vector, field, settings)?.into_iter();
    if element_of(settings) == "FLOAT64" {
        return Ok(numbers.flat_map(f64::to_le_bytes).collect());
    }
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the numbers were 32 bit floats before"
    )]
    let small = numbers.flat_map(|number| (number as f32).to_le_bytes());
    Ok(small.collect())
}

/// The fields that a read asks for.
pub(super) fn wanted(definition: &Definition, include_vectors: bool) -> Vec<&Field> {
    let fields = definition.fields().iter();
    fields
        .filter(|field| include_vectors || field.as_vector().is_none())
        .collect()
}

/// The values of a hash in an answer.
pub(super) fn values_of(answer: &redis::Value) -> Result<Vec<Option<Vec<u8>>>> {
    Ok(from_redis_value_ref(answer).map_err(|error| Failure::Redis(error.into()))?)
}

/// The record of a hash. The values are in the order of the fields. A value that is not there stays away, and the framework says so.
pub(super) fn from_hash(fields: &[&Field], values: Vec<Option<Vec<u8>>>) -> Result<StoredRecord> {
    let mut record = StoredRecord::default();
    for (field, value) in fields.iter().zip(values) {
        let Some(value) = value else {
            continue;
        };
        let name = field.storage_name().to_owned();
        if let Some(settings) = field.as_vector() {
            let vector = vector_of(&value, settings).ok_or_else(|| unreadable(field))?;
            record.vectors.insert(name, vector);
        } else {
            let value = value_of(value, field).ok_or_else(|| unreadable(field))?;
            record.values.insert(name, value);
        }
    }
    Ok(record)
}

fn unreadable(field: &Field) -> Error {
    Error::new(
        ErrorKind::IntegrationInvalidResponse,
        format!(
            "The value of the field '{}' in Redis does not fit its type.",
            field.name()
        ),
    )
}

fn value_of(bytes: Vec<u8>, field: &Field) -> Option<Value> {
    let ty = field.ty().unwrap_or(&FieldType::Json);
    if *ty == FieldType::Bytes {
        return Some(BASE64_STANDARD.encode(bytes).into());
    }
    let text = String::from_utf8(bytes).ok()?;
    match ty {
        FieldType::Integer => serde_json::from_str::<Number>(&text)
            .ok()
            .filter(|number| number.is_i64() || number.is_u64())
            .map(Value::from),
        FieldType::Float => serde_json::from_str::<Number>(&text).ok().map(Value::from),
        FieldType::Bool => match text.as_str() {
            "true" => Some(true.into()),
            "false" => Some(false.into()),
            _ => None,
        },
        FieldType::List(_) if is_indexed(field) => Some(text.split(SEPARATOR).collect()),
        FieldType::Json if field.is_key() => Some(text.into()),
        FieldType::Json | FieldType::List(_) => serde_json::from_str(&text).ok(),
        _ => Some(text.into()),
    }
}

fn vector_of(bytes: &[u8], settings: &VectorField) -> Option<Vector> {
    let vector = if element_of(settings) == "FLOAT64" {
        let (numbers, rest) = bytes.as_chunks::<8>();
        let numbers = numbers.iter().map(|number| f64::from_le_bytes(*number));
        rest.is_empty().then(|| Vector::F64(numbers.collect()))
    } else {
        let (numbers, rest) = bytes.as_chunks::<4>();
        let numbers = numbers.iter().map(|number| f32::from_le_bytes(*number));
        rest.is_empty().then(|| Vector::F32(numbers.collect()))
    }?;
    let is_good = vector.dense_len() == Some(settings.dimensions)
        && vector.to_f64()?.iter().all(|number| number.is_finite());
    is_good.then_some(vector)
}

/// The record of the answer to a question for several paths of a document.
pub(super) fn from_json(fields: &[&Field], answer: &[u8]) -> Result<StoredRecord> {
    let Ok(answer) = serde_json::from_slice::<Value>(answer) else {
        return invalid("Redis gave a document that is no JSON.");
    };
    let mut record = StoredRecord::default();
    let (mut answer, only) = match answer {
        Value::Object(answer) => (answer, None),
        // For one path the server gives only its values.
        answer => (JsonMap::new(), Some(answer)),
    };
    if let (Some(only), [field]) = (only, fields) {
        answer.insert(path_of(field), only);
    }
    for field in fields {
        let Some(Value::Array(found)) = answer.remove(&path_of(field)) else {
            continue;
        };
        let Some(value) = found.into_iter().next() else {
            continue;
        };
        let name = field.storage_name().to_owned();
        let Some(settings) = field.as_vector() else {
            record.values.insert(name, value);
            continue;
        };
        let vector = Vector::from_json(value, &settings.element).map_err(|_| unreadable(field))?;
        let Some(vector) = vector else {
            continue;
        };
        if vector.dense_len() != Some(settings.dimensions) {
            return Err(unreadable(field));
        }
        record.vectors.insert(name, vector);
    }
    Ok(record)
}

pub(super) fn path_of(field: &Field) -> String {
    format!("$.{}", field.storage_name())
}
