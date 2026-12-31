//! The one value type of this crate: what a definition holds, what a formula gives, and what the state of a workflow keeps.

pub(crate) mod date;
pub(crate) mod moment;
mod number;
mod record;
mod same;

use std::borrow::Cow;

use agent_framework_core::types::JsonMap;
use serde::{Serialize, Serializer};

pub use number::Number;
pub(crate) use number::Operation;
pub use record::Record;
pub(crate) use same::{Same, without_doubles};

/// A value of a definition, of a formula or of a state.
///
/// It is JSON with two differences: a record keeps its order, and a decimal number has no rounding error.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Value {
    /// Nothing: `null` in JSON.
    #[default]
    Blank,
    /// Yes or no.
    Boolean(bool),
    /// A number.
    Number(Number),
    /// A text.
    Text(String),
    /// Named values.
    Record(Record),
    /// Values in order.
    Table(Vec<Value>),
}

impl Value {
    /// A number with a fraction. A value that is not finite is blank.
    #[must_use]
    pub fn float(value: f64) -> Self {
        Number::from_f64(value).map_or(Self::Blank, Self::Number)
    }

    /// True for nothing.
    #[must_use]
    pub fn is_blank(&self) -> bool {
        matches!(self, Self::Blank)
    }

    /// The text, when it is one.
    #[must_use]
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            _ => None,
        }
    }

    /// The number, when it is one.
    #[must_use]
    pub fn as_number(&self) -> Option<Number> {
        match self {
            Self::Number(number) => Some(*number),
            _ => None,
        }
    }

    /// Yes or no, when it is one of them.
    #[must_use]
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Boolean(value) => Some(*value),
            _ => None,
        }
    }

    /// The record, when it is one.
    #[must_use]
    pub fn as_record(&self) -> Option<&Record> {
        match self {
            Self::Record(record) => Some(record),
            _ => None,
        }
    }

    /// The values, when it is a table.
    #[must_use]
    pub fn as_table(&self) -> Option<&[Self]> {
        match self {
            Self::Table(rows) => Some(rows),
            _ => None,
        }
    }

    /// The field of a record.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Self> {
        self.as_record()?.get(name)
    }

    /// Writes each date of a formula as a text in the form of ISO 8601.
    pub(crate) fn without_dates(self) -> Self {
        match self {
            Self::Number(number) => match number.as_moment() {
                Some(moment) => Self::Text(moment.to_iso()),
                None => self,
            },
            Self::Record(mut record) => {
                for value in record.values_mut() {
                    *value = std::mem::take(value).without_dates();
                }
                Self::Record(record)
            }
            Self::Table(rows) => Self::Table(rows.into_iter().map(Self::without_dates).collect()),
            value => value,
        }
    }

    /// False for nothing, `false`, zero, and for an empty text, record or table.
    #[must_use]
    pub fn is_truthy(&self) -> bool {
        match self {
            Self::Blank => false,
            Self::Boolean(value) => *value,
            Self::Number(number) => !number.is_zero(),
            Self::Text(text) => !text.is_empty(),
            Self::Record(record) => !record.is_empty(),
            Self::Table(rows) => !rows.is_empty(),
        }
    }

    /// The kind for an error message. A message never shows the value itself.
    pub(crate) fn kind(&self) -> &'static str {
        match self {
            Self::Blank => "blank",
            Self::Boolean(_) => "a boolean",
            Self::Number(number) => match number.as_moment() {
                Some(_) => "a date",
                None => "a number",
            },
            Self::Text(_) => "a text",
            Self::Record(_) => "a record",
            Self::Table(_) => "a table",
        }
    }

    /// The value as a text for a person or a model: nothing is empty, a record or a table is JSON.
    #[must_use]
    pub fn to_text(&self) -> Cow<'_, str> {
        match self {
            Self::Blank => Cow::Borrowed(""),
            Self::Boolean(true) => Cow::Borrowed("true"),
            Self::Boolean(false) => Cow::Borrowed("false"),
            Self::Number(number) => Cow::Owned(number.to_string()),
            Self::Text(text) => Cow::Borrowed(text),
            Self::Record(_) | Self::Table(_) => Cow::Owned(self.to_json_text()),
        }
    }

    /// The JSON as a text, with the fields in order.
    #[must_use]
    pub fn to_json_text(&self) -> String {
        // The value has only names and values that JSON knows.
        serde_json::to_string(self).unwrap_or_default()
    }

    /// The value as JSON.
    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        match self {
            Self::Blank => serde_json::Value::Null,
            Self::Boolean(value) => (*value).into(),
            Self::Number(number) => match number.as_moment() {
                Some(moment) => moment.to_iso().into(),
                None => serde_json::Value::Number(number.to_json()),
            },
            Self::Text(text) => text.as_str().into(),
            Self::Record(record) => serde_json::Value::Object(record.to_json()),
            Self::Table(rows) => rows.iter().map(Self::to_json).collect(),
        }
    }
}

impl Record {
    /// The record as a JSON object.
    #[must_use]
    pub fn to_json(&self) -> JsonMap {
        self.iter()
            .map(|(name, value)| (name.to_owned(), value.to_json()))
            .collect()
    }
}

impl Serialize for Value {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Blank => serializer.serialize_unit(),
            Self::Boolean(value) => serializer.serialize_bool(*value),
            Self::Number(number) => match number.as_moment() {
                Some(moment) => serializer.serialize_str(&moment.to_iso()),
                None => number.to_json().serialize(serializer),
            },
            Self::Text(text) => serializer.serialize_str(text),
            Self::Record(record) => serializer.collect_map(record.iter()),
            Self::Table(rows) => serializer.collect_seq(rows),
        }
    }
}

impl From<&serde_json::Value> for Value {
    fn from(value: &serde_json::Value) -> Self {
        use serde_json::Value as Json;
        match value {
            Json::Null => Self::Blank,
            Json::Bool(value) => Self::Boolean(*value),
            Json::Number(number) => Self::Number(Number::from_json(number)),
            Json::String(text) => Self::Text(text.clone()),
            Json::Array(items) => Self::Table(items.iter().map(Self::from).collect()),
            Json::Object(fields) => Self::Record(fields.into()),
        }
    }
}

impl From<serde_json::Value> for Value {
    fn from(value: serde_json::Value) -> Self {
        Self::from(&value)
    }
}

impl From<&JsonMap> for Record {
    fn from(fields: &JsonMap) -> Self {
        fields.iter().collect()
    }
}

impl From<bool> for Value {
    fn from(value: bool) -> Self {
        Self::Boolean(value)
    }
}

impl From<Number> for Value {
    fn from(value: Number) -> Self {
        Self::Number(value)
    }
}

impl From<&str> for Value {
    fn from(value: &str) -> Self {
        Self::Text(value.to_owned())
    }
}

impl From<String> for Value {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

impl From<Record> for Value {
    fn from(value: Record) -> Self {
        Self::Record(value)
    }
}

impl<T: Into<Self>> From<Vec<T>> for Value {
    fn from(values: Vec<T>) -> Self {
        Self::Table(values.into_iter().map(Into::into).collect())
    }
}

macro_rules! from_whole {
    ($($kind:ty),*) => {$(
        impl From<$kind> for Value {
            fn from(value: $kind) -> Self {
                Self::Number(value.into())
            }
        }
    )*};
}
from_whole!(i32, i64, u32, u64, usize);
