//! Records as documents.

use agent_framework_types::{Error, ErrorKind, Result};
use agent_framework_vectors::store::{NumberRange, StoredRecord, has_type};
use agent_framework_vectors::{Definition, Field, FieldType, Vector};
use mongodb::bson::{Bson, Document, doc};
use serde_json::Value;

use super::{MongoError, from_bson, plain_bson, to_bson};

/// The key of each document.
pub const ID: &str = "_id";

/// The name of a field in the documents.
#[must_use]
pub fn name_of(field: &Field) -> &str {
    if field.is_key() {
        ID
    } else {
        field.storage_name()
    }
}

fn value_of(store: &str, field: &Field, value: &Value) -> Result<Bson> {
    let ty = field.ty().unwrap_or(&FieldType::Json);
    let place =
        |kind, what: &str| Error::new(kind, format!("{store} field '{}' {what}.", field.name()));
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

/// The numbers of a vector, all as floats.
///
/// # Errors
///
/// It is no list of numbers, or a number is not finite.
pub fn vector_to_bson(store: &str, vector: &Vector) -> Result<Bson> {
    let all = NumberRange {
        smallest: f64::MIN,
        biggest: f64::MAX,
        is_whole: false,
    };
    match all.encode(vector, store)? {
        Value::Array(numbers) => {
            let numbers = numbers.iter().filter_map(Value::as_f64);
            Ok(Bson::Array(numbers.map(Bson::Double).collect()))
        }
        other => plain_bson(&other),
    }
}

/// The document of a record with this key. A value that is missing is null.
///
/// # Errors
///
/// A value does not fit its field.
pub fn encode_record(
    store: &str,
    record: &StoredRecord,
    definition: &Definition,
    id: Bson,
) -> Result<Document> {
    let mut document = doc! { ID: id };
    for field in definition.fields().iter().filter(|field| !field.is_key()) {
        let name = field.storage_name();
        let value = if field.as_vector().is_some() {
            let vector = record.vectors.get(name);
            let vector = vector.map(|vector| vector_to_bson(store, vector));
            vector.transpose()?.unwrap_or(Bson::Null)
        } else {
            value_of(
                store,
                field,
                record.values.get(name).unwrap_or(&Value::Null),
            )?
        };
        document.insert(name, value);
    }
    Ok(document)
}

/// The record of a document. What another program adds is left out. A field that is not there stays away: then the framework says which
/// one is missing.
///
/// # Errors
///
/// The document has no key, or a vector has a wrong form.
pub fn decode_record(
    store: &str,
    mut document: Document,
    definition: &Definition,
    vectors: bool,
) -> Result<StoredRecord> {
    if !document.contains_key(ID) {
        return Err(MongoError::invalid(store, "has a document without '_id'").into());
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
            Error::from(MongoError::invalid(store, &text)).with_source(error)
        })?;
        if let Some(vector) = vector {
            record.vectors.insert(name.to_owned(), vector);
        }
    }
    Ok(record)
}

/// Takes the score out of a match.
///
/// # Errors
///
/// The score is missing or not finite.
pub fn take_score(store: &str, document: &mut Document, name: &str) -> Result<f64> {
    let score = match document.remove(name) {
        Some(Bson::Double(score)) => Some(score),
        Some(Bson::Int32(score)) => Some(f64::from(score)),
        _ => None,
    };
    let score = score.filter(|score| score.is_finite());
    let text = "has a match without a finite score";
    score.ok_or_else(|| MongoError::invalid(store, text).into())
}
