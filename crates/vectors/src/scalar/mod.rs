//! Values of a record with their meaning: a text in a date field is a date.

mod decimal;
pub(crate) mod time;

use std::cmp::Ordering;

use serde_json::Value;
use uuid::Uuid;

use crate::definition::FieldType;
use crate::equal::{compare_numbers, json_equal};

use decimal::Decimal;
use time::Moment;

/// A value that can be compared.
#[derive(Debug, Clone)]
pub(crate) enum Scalar<'a> {
    /// All that JSON can compare on its own.
    Json(&'a Value),
    Moment(Moment),
    /// Days or nanoseconds.
    Count(i128),
    Uuid(Uuid),
    Decimal(Decimal),
}

impl<'a> Scalar<'a> {
    /// Reads a value for a field of this type. `None`: the value does not have the form of the type.
    pub(crate) fn read(value: &'a Value, ty: &FieldType) -> Option<Self> {
        if value.is_null() {
            return Some(Self::Json(value));
        }
        let text = value.as_str();
        match ty {
            FieldType::DateTime => time::parse_date_time(text?).map(Self::Moment),
            FieldType::Time => time::parse_time(text?).map(Self::Moment),
            FieldType::Date => time::parse_date(text?).map(Self::Count),
            FieldType::Duration => time::parse_duration(text?).map(Self::Count),
            FieldType::Uuid => Uuid::parse_str(text?).ok().map(Self::Uuid),
            FieldType::Decimal => match value {
                Value::Number(number) if !number.is_f64() => {
                    Decimal::parse(&number.to_string()).map(Self::Decimal)
                }
                _ => Decimal::parse(text?).map(Self::Decimal),
            },
            _ => Some(Self::Json(value)),
        }
    }

    pub(crate) fn equals(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Json(left), Self::Json(right)) => json_equal(left, right),
            _ => self.compare(other) == Some(Ordering::Equal),
        }
    }

    /// `None`: these two have no order, for example a text and a number.
    pub(crate) fn compare(&self, other: &Self) -> Option<Ordering> {
        match (self, other) {
            (Self::Json(Value::Number(left)), Self::Json(Value::Number(right))) => {
                Some(compare_numbers(left, right))
            }
            (Self::Json(Value::String(left)), Self::Json(Value::String(right))) => {
                Some(left.cmp(right))
            }
            (Self::Json(Value::Bool(left)), Self::Json(Value::Bool(right))) => {
                Some(left.cmp(right))
            }
            (Self::Moment(left), Self::Moment(right)) => left.compare(right),
            (Self::Count(left), Self::Count(right)) => Some(left.cmp(right)),
            (Self::Uuid(left), Self::Uuid(right)) => Some(left.cmp(right)),
            (Self::Decimal(left), Self::Decimal(right)) => Some(left.compare(right)),
            _ => None,
        }
    }
}
