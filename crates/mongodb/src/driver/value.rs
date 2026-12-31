//! JSON and BSON.

use agent_framework_types::{Error, ErrorKind, Result};
use agent_framework_vectors::FieldType;
use agent_framework_vectors::store::time::{read_date_time, write_date_time};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use mongodb::bson::oid::ObjectId;
use mongodb::bson::raw::RawDocumentBuf;
use mongodb::bson::spec::BinarySubtype;
use mongodb::bson::{Binary, Bson, DateTime, Document};
use serde_json::{Number, Value, json};

/// The most bytes of a document.
pub const LARGEST_DOCUMENT: usize = 16 * 1024 * 1024;

/// The first float that is too big for a whole number.
const LIMIT: f64 = 9_223_372_036_854_775_808.0;

fn too_big() -> Error {
    Error::new(
        ErrorKind::InvalidValue,
        "A whole number must fit in 64 bits with a sign.",
    )
}

/// The value as BSON with the meaning of its type: a text in a date field becomes a date. `None`: it does not have the form of the type.
///
/// A whole number like `2.0` fits a field for whole numbers. A date keeps milliseconds, because BSON has no more.
///
/// # Errors
///
/// A whole number is too big, or a name in an object has a zero byte.
pub fn to_bson(value: &Value, ty: &FieldType) -> Result<Option<Bson>> {
    if value.is_null() {
        return Ok(Some(Bson::Null));
    }
    let text = value.as_str();
    Ok(match ty {
        FieldType::Integer => match value {
            Value::Number(number) => whole(number)?.map(Bson::Int64),
            _ => None,
        },
        FieldType::Float => value.as_f64().map(Bson::Double),
        FieldType::Bool => value.as_bool().map(Bson::Boolean),
        FieldType::DateTime => text.and_then(read_date_time).map(|micros| {
            let millis = micros.div_euclid(1000);
            Bson::DateTime(DateTime::from_millis(millis))
        }),
        FieldType::Bytes => {
            let bytes = text.and_then(|text| STANDARD.decode(text).ok());
            bytes.map(|bytes| {
                Bson::Binary(Binary {
                    subtype: BinarySubtype::Generic,
                    bytes,
                })
            })
        }
        FieldType::List(item) => match value {
            Value::Array(items) => {
                let items = items.iter().map(|value| to_bson(value, item));
                items.collect::<Result<Option<_>>>()?.map(Bson::Array)
            }
            _ => None,
        },
        FieldType::Other(name) if name == "ObjectId" => text
            .and_then(|text| ObjectId::parse_str(text).ok())
            .map(Bson::ObjectId),
        FieldType::Json | FieldType::Other(_) => Some(plain_bson(value)?),
        _ => text.map(|text| Bson::String(text.to_owned())),
    })
}

fn whole(number: &Number) -> Result<Option<i64>> {
    if let Some(number) = number.as_i64() {
        return Ok(Some(number));
    }
    let Some(float) = number.as_f64() else {
        return Ok(None);
    };
    if float.fract() != 0.0 {
        return Ok(None);
    }
    if number.is_u64() || !(-LIMIT..LIMIT).contains(&float) {
        return Err(too_big());
    }
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the number is whole and in the range"
    )]
    let whole = float as i64;
    Ok(Some(whole))
}

/// The value as BSON without a type.
///
/// # Errors
///
/// A whole number is too big, or a name in an object has a zero byte.
pub fn plain_bson(value: &Value) -> Result<Bson> {
    Ok(match value {
        Value::Null => Bson::Null,
        Value::Bool(value) => Bson::Boolean(*value),
        Value::String(text) => Bson::String(text.clone()),
        Value::Number(number) if number.is_u64() || number.is_i64() => {
            Bson::Int64(number.as_i64().ok_or_else(too_big)?)
        }
        Value::Number(number) => number.as_f64().map_or(Bson::Null, Bson::Double),
        Value::Array(items) => {
            let items = items.iter().map(plain_bson);
            Bson::Array(items.collect::<Result<_>>()?)
        }
        Value::Object(map) => {
            let mut document = Document::new();
            for (name, value) in map {
                if name.contains('\0') {
                    return Err(Error::new(
                        ErrorKind::InvalidType,
                        "A name in an object must not have a zero byte.",
                    ));
                }
                document.insert(name, plain_bson(value)?);
            }
            Bson::Document(document)
        }
    })
}

/// The server compares two objects with the order of their names, and JSON has no such order. So a filter must not have one.
///
/// # Errors
///
/// The value is an object or a list with one.
pub fn refuse_objects(store: &str, value: &Value) -> Result<()> {
    match value {
        Value::Object(_) => Err(Error::new(
            ErrorKind::Unsupported,
            format!(
                "{store} filters do not compare objects, because the server compares the order of their names too."
            ),
        )),
        Value::Array(items) => {
            let mut items = items.iter();
            items.try_for_each(|item| refuse_objects(store, item))
        }
        _ => Ok(()),
    }
}

/// The JSON form of a value of a field with this type.
///
/// What JSON does not have becomes the text of the BSON value. A float that is not a number becomes null.
#[must_use]
pub fn from_bson(value: Bson, ty: &FieldType) -> Value {
    match value {
        Bson::Null | Bson::Undefined => Value::Null,
        Bson::Boolean(value) => json!(value),
        Bson::Int32(number) => json!(number),
        Bson::Int64(number) => json!(number),
        // Another program can write a whole number as a float.
        Bson::Double(number) => match Number::from_f64(number) {
            Some(float) if *ty == FieldType::Integer => {
                let whole = whole(&float).ok().flatten();
                whole.map_or(Value::Number(float), |whole| json!(whole))
            }
            float => float.map_or(Value::Null, Value::Number),
        },
        Bson::String(text) | Bson::Symbol(text) | Bson::JavaScriptCode(text) => json!(text),
        Bson::ObjectId(id) => json!(id.to_hex()),
        Bson::DateTime(time) => {
            let micros = time.timestamp_millis().checked_mul(1000);
            micros.and_then(write_date_time).into()
        }
        Bson::Binary(binary) => json!(STANDARD.encode(binary.bytes)),
        Bson::Array(items) => {
            let item = match ty {
                FieldType::List(item) => item,
                _ => &FieldType::Json,
            };
            let items = items.into_iter();
            items.map(|value| from_bson(value, item)).collect()
        }
        Bson::Document(document) => {
            let fields = document.into_iter();
            let fields = fields.map(|(name, value)| (name, from_bson(value, &FieldType::Json)));
            Value::Object(fields.collect())
        }
        other => json!(other.to_string()),
    }
}

/// A record in the form for the wire.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Encoded {
    /// The value of `_id`.
    pub id: Bson,
    /// The whole document.
    pub document: RawDocumentBuf,
}

/// Makes the bytes of a document and checks their number. `position` is its place in the batch, for a message.
///
/// # Errors
///
/// The document is too big, or it is nested too deep.
pub fn encode(store: &str, document: &Document, position: usize) -> Result<Encoded> {
    let wrong = |text| Error::new(ErrorKind::InvalidValue, text);
    let bytes = RawDocumentBuf::try_from(document).map_err(|error| {
        wrong(format!(
            "{store} record {position} cannot be written as BSON."
        ))
        .with_source(error)
    })?;
    let size = bytes.as_bytes().len();
    if size > LARGEST_DOCUMENT {
        return Err(wrong(format!(
            "{store} record {position} needs {size} bytes and exceeds the 16 MiB BSON document limit."
        )));
    }
    Ok(Encoded {
        id: document.get("_id").cloned().unwrap_or_default(),
        document: bytes,
    })
}
