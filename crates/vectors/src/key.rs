//! The key of a record.

use std::fmt;

use agent_framework_types::{Error, ErrorKind, Result};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::definition::FieldType;

/// The key of a record.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum Key {
    /// A text. Also for a key type that only one store has.
    Text(String),
    /// A whole number.
    Integer(i64),
    /// A UUID.
    Uuid(Uuid),
}

impl Key {
    /// Reads the JSON form of a key of this type.
    ///
    /// # Errors
    ///
    /// The value is not a key of this type.
    pub fn from_json(value: &Value, ty: &FieldType) -> Result<Self> {
        let key = match (value, ty) {
            (Value::String(text), FieldType::Uuid) => {
                let uuid = Uuid::parse_str(text).map_err(|error| {
                    Error::new(ErrorKind::InvalidValue, "Key must be a valid UUID string.")
                        .with_source(error)
                })?;
                Some(Self::Uuid(uuid))
            }
            (Value::String(text), FieldType::Text | FieldType::Json | FieldType::Other(_)) => {
                Some(Self::Text(text.clone()))
            }
            (Value::Number(number), FieldType::Integer | FieldType::Json) => {
                number.as_i64().map(Self::Integer)
            }
            _ => None,
        };
        key.ok_or_else(|| wrong_type(ty))
    }

    /// The same key, as the type of the definition. So a text can name a record with a UUID.
    ///
    /// # Errors
    ///
    /// The key does not have this type.
    pub fn into_type(self, ty: &FieldType) -> Result<Self> {
        match (&self, ty) {
            (Self::Text(text), FieldType::Uuid) => Self::from_json(&json!(text), ty),
            (Self::Text(_), FieldType::Text | FieldType::Json | FieldType::Other(_))
            | (Self::Integer(_), FieldType::Integer | FieldType::Json)
            | (Self::Uuid(_), FieldType::Uuid | FieldType::Json) => Ok(self),
            _ => Err(wrong_type(ty)),
        }
    }

    /// The JSON form: a text or a number.
    #[must_use]
    pub fn to_json(&self) -> Value {
        match self {
            Self::Text(text) => json!(text),
            Self::Integer(number) => json!(number),
            Self::Uuid(uuid) => json!(uuid.to_string()),
        }
    }

    /// The JSON schema of a key of this type, for a model. A type that only one store knows has none.
    ///
    /// # Errors
    ///
    /// The type has no JSON schema.
    pub fn json_schema(ty: &FieldType) -> Result<Value> {
        match ty {
            FieldType::Text | FieldType::Integer | FieldType::Uuid => Ok(ty.json_schema()),
            _ => Err(Error::new(
                ErrorKind::Unsupported,
                format!("Key type '{ty}' has no portable JSON schema."),
            )),
        }
    }
}

fn wrong_type(ty: &FieldType) -> Error {
    Error::new(
        ErrorKind::InvalidType,
        format!("Key value must match the declared '{ty}' key type."),
    )
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text(text) => f.write_str(text),
            Self::Integer(number) => number.fmt(f),
            Self::Uuid(uuid) => uuid.fmt(f),
        }
    }
}

macro_rules! from {
    ($($ty:ty => $kind:ident;)*) => {
        $(impl From<$ty> for Key {
            fn from(value: $ty) -> Self {
                Self::$kind(value.into())
            }
        })*
    };
}

from! {
    String => Text;
    &str => Text;
    &String => Text;
    i64 => Integer;
    i32 => Integer;
    u32 => Integer;
    Uuid => Uuid;
}

impl From<&Self> for Key {
    fn from(key: &Self) -> Self {
        key.clone()
    }
}
