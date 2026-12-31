//! Records as documents.

use agent_framework_types::{Error, ErrorKind, Result};
use agent_framework_vectors::store::StoredRecord;
use agent_framework_vectors::{Definition, FieldType, Key};
use mongodb::bson::oid::ObjectId;
use mongodb::bson::{Bson, Document};

use crate::STORE;
use crate::driver::encode_record;
use crate::schema::object_id;

/// The `_id` for a key.
pub(crate) fn id_of(key: &Key, ty: &FieldType) -> Result<Bson> {
    match key {
        Key::Integer(number) => Ok(Bson::Int64(*number)),
        Key::Text(text) if *ty == object_id() => match ObjectId::parse_str(text) {
            Ok(id) => Ok(Bson::ObjectId(id)),
            Err(_) => {
                crate::wrong("A MongoDB ObjectId key must contain 24 hexadecimal characters.")
            }
        },
        Key::Text(text) => Ok(Bson::String(text.clone())),
        _ => Err(Error::new(
            ErrorKind::InvalidType,
            "MongoDB keys must be texts, whole numbers or ObjectIds.",
        )),
    }
}

/// The key and the document of a record. The key is new when the store must make it.
pub(crate) fn encode(record: &StoredRecord, definition: &Definition) -> Result<(Key, Document)> {
    let key = match record.key(definition)? {
        Some(key) => key,
        None if definition.key().is_auto_generated() => Key::Text(ObjectId::new().to_hex()),
        None => {
            return Err(Error::new(
                ErrorKind::InvalidType,
                "A MongoDB record needs a key from the program.",
            ));
        }
    };
    let id = id_of(&key, definition.key_type())?;
    // The same key as a reader gets it.
    let key = match &id {
        Bson::ObjectId(id) => Key::Text(id.to_hex()),
        _ => key,
    };
    let document = encode_record(STORE, record, definition, id)?;
    Ok((key, document))
}

/// What a query leaves out.
pub(crate) fn projection(definition: &Definition, include_vectors: bool) -> Document {
    if include_vectors {
        return Document::new();
    }
    let vectors = definition.vectors();
    vectors
        .map(|(field, _)| (field.storage_name().to_owned(), Bson::Int32(0)))
        .collect()
}
