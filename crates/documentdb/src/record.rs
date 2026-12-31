//! Records as documents.

use agent_framework_mongodb::driver::{ID, MongoError, decode_record, encode_record};
use agent_framework_types::{Error, ErrorKind, Result};
use agent_framework_vectors::store::StoredRecord;
use agent_framework_vectors::{Definition, FieldType, Key};
use serde_json::Value;

use crate::mongodb::bson::{Bson, Document, doc};
use crate::schema::SCORE;
use crate::{STORE, wrong};

const LONGEST_KEY: usize = 2048;

/// The `_id` for a key.
pub(crate) fn id_of(key: &Key) -> Result<Bson> {
    match key {
        Key::Integer(number) => Ok(Bson::Int64(*number)),
        Key::Text(text) if text.len() > LONGEST_KEY => wrong(format!(
            "Azure DocumentDB string keys cannot exceed {LONGEST_KEY} UTF-8 bytes."
        )),
        Key::Text(text) => Ok(Bson::String(text.clone())),
        _ => Err(Error::new(
            ErrorKind::InvalidType,
            "Azure DocumentDB keys must be texts or whole numbers.",
        )),
    }
}

/// The service takes no such names inside a document.
fn check_names(value: &Value, field: &str) -> Result<()> {
    match value {
        Value::Object(map) => map.iter().try_for_each(|(name, value)| {
            if name.is_empty() || name.contains(['\0', '.']) || name.starts_with('$') {
                return Err(Error::new(
                    ErrorKind::InvalidType,
                    format!(
                        "Field '{field}' requires non-empty object keys without '.', '$' prefixes, or NUL."
                    ),
                ));
            }
            check_names(value, field)
        }),
        Value::Array(items) => items.iter().try_for_each(|item| check_names(item, field)),
        _ => Ok(()),
    }
}

/// The key and the document of a record.
pub(crate) fn encode(record: &StoredRecord, definition: &Definition) -> Result<(Key, Document)> {
    let Some(key) = record.key(definition)? else {
        return Err(Error::new(
            ErrorKind::InvalidType,
            "An Azure DocumentDB record needs a key from the program.",
        ));
    };
    for field in definition.data() {
        if let Some(value) = record.values.get(field.storage_name()) {
            check_names(value, field.name())?;
        }
    }
    let document = encode_record(STORE, record, definition, id_of(&key)?)?;
    Ok((key, document))
}

/// Which fields a query gives.
pub(crate) fn projection(definition: &Definition, vectors: bool, score: bool) -> Document {
    let mut projection = doc! { ID: 1 };
    for field in definition.fields() {
        if !field.is_key() && (vectors || field.as_vector().is_none()) {
            projection.insert(field.storage_name(), 1);
        }
    }
    if score {
        projection.insert(SCORE, doc! { "$meta": "searchScore" });
    }
    projection
}

/// The record of a document. A key of another type is an error, because nobody could read the record with it.
pub(crate) fn decode(
    document: Document,
    definition: &Definition,
    vectors: bool,
) -> Result<StoredRecord> {
    let is_text = *definition.key_type() == FieldType::Text;
    let fits = match document.get(ID) {
        Some(Bson::String(_)) => is_text,
        Some(Bson::Int32(_) | Bson::Int64(_)) => !is_text,
        // The decoder says that the key is missing.
        None => true,
        Some(_) => false,
    };
    if !fits {
        let text = "has a key that is not of the type of the definition";
        return Err(MongoError::invalid(STORE, text).into());
    }
    decode_record(STORE, document, definition, vectors)
}
