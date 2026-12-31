//! When a value counts as another kind of value. Everything else is an error, never a guess.

use std::borrow::Cow;
use std::cmp::Ordering;

use crate::value::{Number, Value};

/// A reason without a place. The caller knows the place.
pub(super) type Reason = String;

/// Blank and an empty text are zero, and a text with a number is this number.
pub(super) fn number(value: &Value) -> Result<Number, Reason> {
    match value {
        Value::Blank => Ok(Number::default()),
        Value::Text(text) if text.is_empty() => Ok(Number::default()),
        Value::Boolean(value) => Ok(i32::from(*value).into()),
        Value::Number(number) => Ok(*number),
        Value::Text(text) => {
            Number::parse(text).ok_or_else(|| "The text is not a number".to_owned())
        }
        Value::Record(_) | Value::Table(_) => Err(wrong(value, "a number")),
    }
}

/// Blank is empty. A record and a table have no text.
pub(super) fn text(value: Cow<'_, Value>) -> Result<Cow<'_, str>, Reason> {
    match value {
        Cow::Borrowed(Value::Text(text)) => Ok(Cow::Borrowed(text)),
        Cow::Owned(Value::Text(text)) => Ok(Cow::Owned(text)),
        value if matches!(*value, Value::Record(_) | Value::Table(_)) => {
            Err(wrong(&value, "a text"))
        }
        value => Ok(Cow::Owned(value.to_text().into_owned())),
    }
}

/// Blank and an empty text are false, and each number except zero is true.
pub(super) fn boolean(value: &Value) -> Result<bool, Reason> {
    match value {
        Value::Blank => Ok(false),
        Value::Boolean(value) => Ok(*value),
        Value::Number(number) if number.as_moment().is_none() => Ok(!number.is_zero()),
        Value::Text(text) => match text.to_ascii_lowercase().as_str() {
            "true" => Ok(true),
            "" | "false" => Ok(false),
            _ => Err("The text is not true or false".to_owned()),
        },
        Value::Number(_) | Value::Record(_) | Value::Table(_) => Err(wrong(value, "true or false")),
    }
}

fn wrong(value: &Value, wanted: &str) -> Reason {
    format!("There is {}, but {wanted} is necessary", value.kind())
}

/// Blank is equal to blank only. Two values of another kind are an error, because the author expected something else.
pub(super) fn equal(left: &Value, right: &Value) -> Result<bool, Reason> {
    match (left, right) {
        (Value::Blank, Value::Blank) => Ok(true),
        (Value::Blank, _) | (_, Value::Blank) => Ok(false),
        (Value::Text(left), Value::Text(right)) => Ok(left == right),
        (Value::Number(left), Value::Number(right)) => Ok(left == right),
        (Value::Boolean(left), Value::Boolean(right)) => Ok(left == right),
        _ => Err(format!(
            "{} and {} cannot be compared",
            capital(left.kind()),
            right.kind()
        )),
    }
}

fn capital(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map_or_default(|first| first.to_uppercase().chain(chars).collect())
}

/// The order of two values for `<` and its friends.
pub(super) fn compare(left: &Value, right: &Value) -> Result<Ordering, Reason> {
    let (left, right) = (number(left)?, number(right)?);
    Ok(left.partial_cmp(&right).unwrap_or(Ordering::Equal))
}

/// The value of a row that has only one: `{Value: 1}` is `1`.
pub(super) fn single(row: &Value) -> &Value {
    match row {
        Value::Record(record) if record.len() == 1 => {
            record.iter().next().map_or(row, |(_, value)| value)
        }
        _ => row,
    }
}
