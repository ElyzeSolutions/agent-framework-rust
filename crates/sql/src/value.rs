//! The values of rows and parameters.

use agent_framework_vectors::Vector;
use serde_json::Value;
use uuid::Uuid;

/// A value of a row or of a parameter.
///
/// It has no `non_exhaustive`: a new kind of value must be a compile error in each driver that does not know it.
#[derive(Debug, Clone, PartialEq)]
pub enum SqlValue {
    /// No value.
    Null,
    /// A text.
    Text(String),
    /// A whole number.
    Integer(i64),
    /// A number.
    Float(f64),
    /// True or false.
    Bool(bool),
    /// A UUID.
    Uuid(Uuid),
    /// Bytes.
    Bytes(Vec<u8>),
    /// A date: the days since 1970-01-01.
    Date(i32),
    /// A time: the microseconds since 1970 in UTC.
    DateTime(i64),
    /// JSON.
    Json(Value),
    /// A vector.
    Vector(Vector),
}

/// The values of a row, in the order of the columns.
pub type Row = Vec<SqlValue>;

impl From<&str> for SqlValue {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

impl From<i64> for SqlValue {
    fn from(number: i64) -> Self {
        Self::Integer(number)
    }
}

impl From<f64> for SqlValue {
    fn from(number: f64) -> Self {
        Self::Float(number)
    }
}
