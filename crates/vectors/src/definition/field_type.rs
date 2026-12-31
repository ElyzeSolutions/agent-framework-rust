//! What a key or data field holds.

use std::fmt;

use serde_json::{Value, json};

/// What a key or data field holds. A record is JSON, so this says what a text or a number in it means.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum FieldType {
    /// Any JSON. The normal case for a field without a type.
    #[default]
    Json,
    /// A text.
    Text,
    /// A whole number of 64 bits.
    Integer,
    /// A number.
    Float,
    /// True or false.
    Bool,
    /// Date and time as in RFC 3339: `2026-10-16T01:00:00Z`.
    DateTime,
    /// A date: `2026-10-16`.
    Date,
    /// A time of a day: `12:30:00`.
    Time,
    /// A length of time as in ISO 8601: `PT2H`.
    Duration,
    /// A UUID as a text.
    Uuid,
    /// A decimal number as a text, so that no digit gets lost: `1.50`.
    Decimal,
    /// Bytes as a base64 text.
    Bytes,
    /// A list with one type of item.
    List(Box<FieldType>),
    /// A type that one store understands, for example `ObjectId`.
    Other(String),
}

impl FieldType {
    /// A list of this type.
    #[must_use]
    pub fn list_of(item: Self) -> Self {
        Self::List(Box::new(item))
    }

    /// The JSON schema for a model that writes a record. A value without a known type can be anything.
    #[must_use]
    pub fn json_schema(&self) -> Value {
        match self {
            Self::Json | Self::Other(_) => json!({}),
            // A text keeps the digits of a decimal number.
            Self::Text | Self::Decimal => json!({"type": "string"}),
            Self::Integer => json!({"type": "integer"}),
            Self::Float => json!({"type": "number"}),
            Self::Bool => json!({"type": "boolean"}),
            Self::DateTime => json!({"type": "string", "format": "date-time"}),
            Self::Date => json!({"type": "string", "format": "date"}),
            Self::Time => json!({"type": "string", "format": "time"}),
            Self::Duration => json!({"type": "string", "format": "duration"}),
            Self::Uuid => json!({"type": "string", "format": "uuid"}),
            Self::Bytes => json!({"type": "string", "contentEncoding": "base64"}),
            Self::List(item) => json!({"type": "array", "items": item.json_schema()}),
        }
    }
}

impl fmt::Display for FieldType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::Json => "json",
            Self::Text => "text",
            Self::Integer => "integer",
            Self::Float => "float",
            Self::Bool => "bool",
            Self::DateTime => "datetime",
            Self::Date => "date",
            Self::Time => "time",
            Self::Duration => "duration",
            Self::Uuid => "uuid",
            Self::Decimal => "decimal",
            Self::Bytes => "bytes",
            Self::List(item) => return write!(f, "list of {item}"),
            Self::Other(name) => name,
        };
        f.write_str(name)
    }
}
