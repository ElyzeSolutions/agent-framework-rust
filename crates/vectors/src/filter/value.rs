//! What a field is compared with.

use serde_json::Value;
use uuid::Uuid;

use super::{Filter, Param};
use crate::key::Key;

/// What a field is compared with. It is JSON: a date or a UUID is a text, and the type of the field says what it means.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum FilterValue {
    /// Nothing, for a test that needs no value.
    None,
    /// A value.
    Json(Value),
    /// Something that cannot be a value, and why. The check of the filter gives it as an error.
    Invalid(&'static str),
    /// A value that the model gives. Only a search tool can use it.
    Param(Box<Param>),
    /// A filter for the values inside of the field, for an operator of one store. Its field names start inside of the field.
    Filter(Box<Filter>),
}

impl From<Value> for FilterValue {
    fn from(value: Value) -> Self {
        Self::Json(value)
    }
}

impl From<Param> for FilterValue {
    fn from(param: Param) -> Self {
        Self::Param(Box::new(param))
    }
}

impl From<Filter> for FilterValue {
    fn from(filter: Filter) -> Self {
        Self::Filter(Box::new(filter))
    }
}

impl From<f64> for FilterValue {
    fn from(value: f64) -> Self {
        // `Value::from` makes null of such a number, and "not equal to null" is true for nearly every record.
        if value.is_finite() {
            Self::Json(value.into())
        } else {
            Self::Invalid("Filter numbers must be finite.")
        }
    }
}

impl From<f32> for FilterValue {
    fn from(value: f32) -> Self {
        f64::from(value).into()
    }
}

impl From<Uuid> for FilterValue {
    fn from(value: Uuid) -> Self {
        Self::Json(value.to_string().into())
    }
}

impl From<&Key> for FilterValue {
    fn from(key: &Key) -> Self {
        Self::Json(key.to_json())
    }
}

macro_rules! from_json {
    ($($ty:ty)*) => {
        $(impl From<$ty> for FilterValue {
            fn from(value: $ty) -> Self {
                Self::Json(value.into())
            }
        })*
    };
}

from_json!(bool i8 i16 i32 i64 u8 u16 u32 u64 usize String &str);

impl<T: Into<Self>> From<Vec<T>> for FilterValue {
    fn from(items: Vec<T>) -> Self {
        items.into_iter().collect()
    }
}

impl<T: Into<Self>, const N: usize> From<[T; N]> for FilterValue {
    fn from(items: [T; N]) -> Self {
        items.into_iter().collect()
    }
}

impl<T: Into<Self>> FromIterator<T> for FilterValue {
    fn from_iter<I: IntoIterator<Item = T>>(items: I) -> Self {
        let mut values = Vec::new();
        for item in items {
            match item.into() {
                Self::Json(value) => values.push(value),
                Self::None => values.push(Value::Null),
                Self::Invalid(reason) => return Self::Invalid(reason),
                Self::Param(_) => {
                    return Self::Invalid(
                        "Param must be the entire Filter value, not nested inside a collection or mapping.",
                    );
                }
                Self::Filter(_) => {
                    return Self::Invalid("A list in a Filter value cannot contain filters.");
                }
            }
        }
        Self::Json(Value::Array(values))
    }
}
