//! Turns records into the form for a store, and back.

use std::collections::BTreeMap;

use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use serde::Serialize;
use serde_json::Value;

use super::{Collection, Record};
use crate::definition::{Definition, Field, VectorField};
use crate::key::Key;
use crate::store::StoredRecord;
use crate::vector::Vector;

/// A record with storage names.
pub(super) struct Encoded {
    pub(super) values: JsonMap,
    pub(super) vectors: BTreeMap<String, VectorSource>,
}

/// What a vector field holds on its way to the store.
pub(super) enum VectorSource {
    /// The value of the record: a vector, a text to embed, or null.
    Record(Value),
    /// The answer of an embedding client.
    Client(Vector),
}

/// Takes the fields of the definition out of a record.
pub(super) fn encode(record: &impl Serialize, definition: &Definition) -> Result<Encoded> {
    let Value::Object(mut json) = serde_json::to_value(record)? else {
        return Err(Error::new(
            ErrorKind::InvalidType,
            "Vector store records must serialize to mappings.",
        ));
    };
    let mut encoded = Encoded {
        values: JsonMap::new(),
        vectors: BTreeMap::new(),
    };
    for field in definition.fields() {
        let value = json.remove(field.name());
        let value = value.or_else(|| json.remove(field.storage_name()));
        let name = field.storage_name().to_owned();
        let value = match value {
            None | Some(Value::Null) if field.is_auto_generated() => continue,
            Some(value) => value,
            None => {
                return Err(Error::new(
                    ErrorKind::InvalidValue,
                    format!("Record is missing vector store field '{}'.", field.name()),
                ));
            }
        };
        if field.as_vector().is_some() {
            encoded.vectors.insert(name, VectorSource::Record(value));
        } else if field.is_key() {
            let key = Key::from_json(&value, definition.key_type())?;
            encoded.values.insert(name, key.to_json());
        } else {
            encoded.values.insert(name, value);
        }
    }
    Ok(encoded)
}

/// Reads a vector and checks it against its field.
pub(super) fn read_vector(
    source: VectorSource,
    field: &Field,
    settings: &VectorField,
    index: usize,
) -> Result<Option<Vector>> {
    let place = || format!("Record at index {index}, vector field '{}'", field.name());
    let vector = match source {
        VectorSource::Record(value) => Vector::from_json(value, &settings.element)
            .map_err(|error| name_place(&error, &place()))?,
        VectorSource::Client(vector) => Some(vector),
    };
    vector
        .map(|vector| fit(vector, settings, place))
        .transpose()
}

/// Checks the dimensions of a list of numbers, and gives it the number type of the field.
pub(super) fn fit(
    vector: Vector,
    settings: &VectorField,
    place: impl Fn() -> String,
) -> Result<Vector> {
    let expected = settings.dimensions;
    match vector.dense_len() {
        Some(length) if length != expected => Err(Error::new(
            ErrorKind::InvalidValue,
            format!("{} expects {expected} dimensions; got {length}.", place()),
        )),
        _ => vector
            .into_element(&settings.element)
            .map_err(|error| name_place(&error, &place())),
    }
}

fn name_place(error: &Error, place: &str) -> Error {
    Error::new(error.kind(), format!("{place} {}.", error.message()))
}

impl<T: Record> Collection<T> {
    /// The key and the data fields of a record, with storage names.
    pub(crate) fn values_of(&self, record: &T) -> Result<JsonMap> {
        encode(record, self.definition()).map(|record| record.values)
    }

    /// The fields of the definition as the record type writes them, with their names in the record. A tool gives it to a model.
    pub(crate) fn to_json(&self, record: &T, include_vectors: bool) -> Result<Value> {
        let definition = self.definition();
        let encoded = encode(record, definition)?;
        let mut values = encoded.values;
        for (name, vector) in encoded.vectors {
            if let (true, VectorSource::Record(value)) = (include_vectors, vector) {
                values.insert(name, value);
            }
        }
        let named = definition.fields().iter().filter_map(|field| {
            let value = values.remove(field.storage_name())?;
            Some((field.name().to_owned(), value))
        });
        Ok(Value::Object(named.collect()))
    }

    pub(crate) fn read_stored(
        &self,
        records: Vec<StoredRecord>,
        include_vectors: bool,
    ) -> Result<Vec<T>> {
        let records = records.into_iter();
        let records = records.map(|record| decode(record, self.definition(), include_vectors));
        records.collect()
    }
}

/// Gives a stored record its names back.
pub(super) fn decode<T: Record>(
    mut stored: StoredRecord,
    definition: &Definition,
    include_vectors: bool,
) -> Result<T> {
    let wrong = |message| Error::new(ErrorKind::IntegrationInvalidResponse, message);
    let mut json = JsonMap::new();
    for field in definition.fields() {
        let storage_name = field.storage_name();
        let value = if field.as_vector().is_some() {
            if !include_vectors {
                continue;
            }
            let vector = stored.vectors.remove(storage_name);
            vector.map_or(Value::Null, |vector| vector.to_json())
        } else {
            stored.values.remove(storage_name).ok_or_else(|| {
                wrong(format!(
                    "Vector store response is missing required field '{storage_name}'."
                ))
            })?
        };
        json.insert(field.name().to_owned(), value);
    }
    serde_json::from_value(Value::Object(json)).map_err(|error| {
        wrong(format!(
            "A stored record does not fit the record type: {error}"
        ))
        .with_source(error)
    })
}
