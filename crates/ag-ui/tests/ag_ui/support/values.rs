//! JSON values as Python uses its own values.

use std::borrow::Borrow;
use std::collections::BTreeSet;

use agent_framework_core::types::{JsonMap, Letters, spaced_json};
use serde_json::Value;

/// The fields of an object.
pub fn object(value: &Value) -> JsonMap {
    value.as_object().expect("an object").clone()
}

/// The objects in a list.
pub fn objects(value: &Value) -> Vec<JsonMap> {
    items(value).map(object).collect()
}

/// The places of a list. Nothing for `null`.
pub fn items(value: &Value) -> std::slice::Iter<'_, Value> {
    match value {
        Value::Array(items) => items.iter(),
        Value::Null => [].iter(),
        other => panic!("not a list: {other}"),
    }
}

pub fn len(value: &Value) -> usize {
    match value {
        Value::Array(items) => items.len(),
        Value::Object(fields) => fields.len(),
        Value::String(text) => text.chars().count(),
        other => panic!("no length: {other}"),
    }
}

/// `part in value`: a key of an object, a part of a text, or a place of a list.
pub fn has(value: impl AsValue, part: impl AsValue) -> bool {
    let (value, part) = (value.as_value(), part.as_value());
    match (&value, &part) {
        (Value::Object(fields), Value::String(name)) => fields.contains_key(name),
        (Value::String(text), Value::String(part)) => text.contains(part),
        (Value::Array(items), part) => items.contains(part),
        _ => panic!("cannot look for {part} in {value}"),
    }
}

/// A text or a value.
pub trait AsValue {
    fn as_value(&self) -> Value;
}

impl AsValue for &str {
    fn as_value(&self) -> Value {
        (*self).into()
    }
}

impl AsValue for String {
    fn as_value(&self) -> Value {
        self.as_str().into()
    }
}

impl AsValue for Value {
    fn as_value(&self) -> Value {
        self.clone()
    }
}

impl<T: AsValue> AsValue for &T {
    fn as_value(&self) -> Value {
        (*self).as_value()
    }
}

/// Does Python take this value as "yes"?
pub fn is_filled(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(yes) => *yes,
        Value::Number(number) => number.as_f64() != Some(0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(fields) => !fields.is_empty(),
    }
}

/// `str(value)`
pub fn text(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned)
}

/// `json.dumps(value)`
pub fn dumps(value: &Value) -> String {
    spaced_json(value, Letters::Ascii, false)
}

/// `json.loads(text)`
pub fn loads(text: &Value) -> Value {
    serde_json::from_str(text.as_str().expect("a text")).expect("JSON")
}

/// `value[-1]`
pub fn last(value: &Value) -> Value {
    items(value).next_back().expect("a last place").clone()
}

/// The places as a set of their JSON.
pub fn set(value: &Value) -> BTreeSet<String> {
    items(value).map(Value::to_string).collect()
}

/// The arguments of a call as an object.
pub fn arguments_of(call: &Value) -> Value {
    match &call["arguments"] {
        Value::Null => Value::Null,
        Value::String(text) => serde_json::from_str(text).unwrap_or_default(),
        other => other.clone(),
    }
}

/// These objects joined. The last one wins.
pub fn joined(values: &[Value]) -> Value {
    let mut all = JsonMap::new();
    for value in values {
        all.extend(object(value));
    }
    all.into()
}

/// These lists in a row.
pub fn chain<T: Borrow<Value>>(lists: &[T]) -> Value {
    let places = lists.iter().flat_map(|list| items(list.borrow()));
    places.cloned().collect()
}

pub fn push(list: &mut Value, item: Value) {
    list.as_array_mut().expect("a list").push(item);
}

/// The call must fail, and the message of the error has this text.
pub fn raises<T>(result: agent_framework_core::types::Result<T>, part: &str) {
    match result {
        Ok(_) => panic!("no error, but expected: {part}"),
        Err(error) => assert!(
            error.to_string().contains(part),
            "`{error}` has not the text `{part}`"
        ),
    }
}

/// `list += more` and `fields.update(more)`
pub fn extend(value: &mut Value, more: &Value) {
    match (value, more) {
        (Value::Array(list), Value::Array(more)) => list.extend(more.iter().cloned()),
        (Value::Object(fields), Value::Object(more)) => fields.extend(more.clone()),
        (value, more) => panic!("cannot add {more} to {value}"),
    }
}

/// `value[range]`
pub fn slice(value: &Value, range: impl std::ops::RangeBounds<usize>) -> Value {
    let bounds = (range.start_bound().cloned(), range.end_bound().cloned());
    value.as_array().expect("a list")[bounds].into()
}
