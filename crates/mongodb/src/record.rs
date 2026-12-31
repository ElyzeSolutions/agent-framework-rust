//! Records as documents.

use agent_framework_types::{Error, ErrorKind, Result};
use agent_framework_vectors::store::{StoredRecord, has_type};
use agent_framework_vectors::{Definition, Field, FieldType, Key, Vector};
use mongodb::bson::oid::ObjectId;
use mongodb::bson::{Bson, Document, doc};
use serde_json::Value;

use crate::driver::{MongoError, from_bson, to_bson};
use crate::schema::{ID, name_of, object_id};
use crate::{STORE, search};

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

fn value_of(field: &Field, value: &Value) -> Result<Bson> {
    let ty = field.ty().unwrap_or(&FieldType::Json);
    let place =
        |kind, what: &str| Error::new(kind, format!("MongoDB field '{}' {what}.", field.name()));
    if !has_type(value, ty) {
        let text = format!("must contain a value of the type '{ty}'");
        return Err(place(ErrorKind::InvalidType, &text));
    }
    let value = to_bson(value, ty).map_err(|error| {
        let text = format!(
            "has a wrong value: {}",
            error.message().trim_end_matches('.')
        );
        place(error.kind(), &text)
    })?;
    value.ok_or_else(|| {
        let text = format!("must contain a value in the form of the type '{ty}'");
        place(ErrorKind::InvalidValue, &text)
    })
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
    let mut document = doc! { ID: id };
    for field in definition.fields() {
        let name = field.storage_name();
        if field.is_key() {
            continue;
        }
        let value = if field.as_vector().is_some() {
            let vector = record.vectors.get(name).map(search::numbers);
            vector.transpose()?.unwrap_or(Bson::Null)
        } else {
            value_of(field, record.values.get(name).unwrap_or(&Value::Null))?
        };
        document.insert(name, value);
    }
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

/// The record of a document. What another program adds is left out. A field that is not there stays away: then the framework says which
/// one is missing.
pub(crate) fn decode(
    mut document: Document,
    definition: &Definition,
    vectors: bool,
) -> Result<StoredRecord> {
    if !document.contains_key(ID) {
        return Err(MongoError::invalid(STORE, "has a document without '_id'").into());
    }
    let mut record = StoredRecord::default();
    for field in definition.fields() {
        let name = field.storage_name();
        let Some(value) = document.remove(name_of(field)) else {
            continue;
        };
        let Some(settings) = field.as_vector() else {
            let ty = field.ty().unwrap_or(&FieldType::Json);
            record.values.insert(name.to_owned(), from_bson(value, ty));
            continue;
        };
        if !vectors {
            continue;
        }
        let value = from_bson(value, &FieldType::Json);
        let vector = Vector::from_json(value, &settings.element).map_err(|error| {
            let text = format!("has a wrong vector '{name}'");
            Error::from(MongoError::invalid(STORE, &text)).with_source(error)
        })?;
        if let Some(vector) = vector {
            record.vectors.insert(name.to_owned(), vector);
        }
    }
    Ok(record)
}
