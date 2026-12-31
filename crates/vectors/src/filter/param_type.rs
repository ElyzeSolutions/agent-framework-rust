//! What a model can write into a parameter.

use agent_framework_types::{Error, ErrorKind, Result};
use serde_json::{Map, Value, json};

use crate::equal::json_equal;

/// What a model can write into a parameter.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum ParamType {
    /// A text.
    Text,
    /// A whole number.
    Integer,
    /// A number.
    Number,
    /// True or false.
    Bool,
    /// Null.
    Null,
    /// One of these values. Each one is a text, a number, a bool or null.
    OneOf(Vec<Value>),
    /// A list of this type.
    List(Box<ParamType>),
    /// Names with values of this type.
    Map(Box<ParamType>),
    /// One of several types.
    AnyOf(Vec<ParamType>),
}

impl ParamType {
    /// One of these values.
    pub fn one_of<T: Into<Value>>(values: impl IntoIterator<Item = T>) -> Self {
        Self::OneOf(values.into_iter().map(Into::into).collect())
    }

    /// A list of this type.
    #[must_use]
    pub fn list_of(item: Self) -> Self {
        Self::List(Box::new(item))
    }

    /// Names with values of this type.
    #[must_use]
    pub fn map_of(value: Self) -> Self {
        Self::Map(Box::new(value))
    }

    /// This type or null.
    #[must_use]
    pub fn or_null(self) -> Self {
        match self {
            Self::AnyOf(mut types) => {
                types.push(Self::Null);
                Self::AnyOf(types)
            }
            ty => Self::AnyOf(vec![ty, Self::Null]),
        }
    }

    /// The names of the JSON types on the first level.
    pub(super) fn json_types(&self) -> Vec<&'static str> {
        let mut names = match self {
            Self::Text => vec!["string"],
            Self::Integer => vec!["integer"],
            Self::Number => vec!["number"],
            Self::Bool => vec!["boolean"],
            Self::Null => vec!["null"],
            Self::List(_) => vec!["array"],
            Self::Map(_) => vec!["object"],
            Self::OneOf(values) => values.iter().map(json_type).collect(),
            Self::AnyOf(types) => types.iter().flat_map(Self::json_types).collect(),
        };
        let mut seen = Vec::new();
        names.retain(|name| {
            let new = !seen.contains(name);
            seen.push(name);
            new
        });
        names
    }

    pub(super) fn schema(&self) -> Result<Map<String, Value>> {
        let schema = match self {
            Self::OneOf(values) => {
                if values.is_empty()
                    || values
                        .iter()
                        .any(|value| value.is_array() || value.is_object())
                {
                    return Err(Error::new(
                        ErrorKind::InvalidType,
                        "Param fixed values must be texts, numbers, bools or null.",
                    ));
                }
                match self.json_types().as_slice() {
                    [one] => json!({"enum": values, "type": one}),
                    several => {
                        let types: Vec<_> = several.iter().map(|ty| json!({"type": ty})).collect();
                        json!({"enum": values, "anyOf": types})
                    }
                }
            }
            Self::AnyOf(types) => {
                let types = types.iter().map(|ty| Ok(Value::Object(ty.schema()?)));
                json!({"anyOf": types.collect::<Result<Vec<_>>>()?})
            }
            Self::List(item) => json!({"type": "array", "items": item.schema()?}),
            Self::Map(value) => json!({"type": "object", "additionalProperties": value.schema()?}),
            simple => json!({"type": simple.json_types().first()}),
        };
        match schema {
            Value::Object(schema) => Ok(schema),
            _ => Ok(Map::new()),
        }
    }

    pub(super) fn accepts(&self, value: &Value) -> bool {
        match self {
            Self::Text => value.is_string(),
            Self::Integer => value.is_i64() || value.is_u64(),
            Self::Number => value.is_number(),
            Self::Bool => value.is_boolean(),
            Self::Null => value.is_null(),
            Self::OneOf(values) => values.iter().any(|known| json_equal(known, value)),
            Self::AnyOf(types) => types.iter().any(|ty| ty.accepts(value)),
            Self::List(item) => value
                .as_array()
                .is_some_and(|items| items.iter().all(|value| item.accepts(value))),
            Self::Map(item) => value
                .as_object()
                .is_some_and(|map| map.values().all(|value| item.accepts(value))),
        }
    }
}

fn json_type(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(number) if number.is_f64() => "number",
        Value::Number(_) => "integer",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}
