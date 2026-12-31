//! Small readers for JSON that a stranger wrote.
//!
//! Python takes the first field that "has a value": an empty text, a zero and an empty list count as absent.

use agent_framework_core::types::{JsonMap, Letters, spaced_json};
use serde_json::Value;

/// Does Python take this value as "there is something"?
pub(crate) fn is_filled(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(yes) => *yes,
        Value::Number(number) => number.as_f64() != Some(0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(fields) => !fields.is_empty(),
    }
}

/// The first of these fields that is filled.
pub(crate) fn first<'a>(fields: &'a JsonMap, names: &[&str]) -> Option<&'a Value> {
    names
        .iter()
        .filter_map(|name| fields.get(*name))
        .find(|value| is_filled(value))
}

/// The first of these fields that is filled, as text.
pub(crate) fn first_text(fields: &JsonMap, names: &[&str]) -> Option<String> {
    first(fields, names).map(text_of)
}

/// A value as a person would read it: a text stays, all others are written.
pub(crate) fn text_of(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => "None".to_owned(),
        Value::Bool(true) => "True".to_owned(),
        Value::Bool(false) => "False".to_owned(),
        other => written(other),
    }
}

/// JSON as Python writes it. A text of a tool result must be the same in both languages.
pub(crate) fn written(value: &Value) -> String {
    spaced_json(value, Letters::Ascii, false)
}

/// The same for an object.
pub(crate) fn written_object(fields: &JsonMap) -> String {
    written(&Value::Object(fields.clone()))
}

/// The text of a tool result: a text stays, all others become JSON.
pub(crate) fn result_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => written(other),
    }
}

/// The number of bytes of the shortest JSON of this value.
pub(crate) fn size(value: &Value) -> usize {
    struct Counter(usize);
    impl std::io::Write for Counter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 = self.0.saturating_add(bytes.len());
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut counter = Counter(0);
    match serde_json::to_writer(&mut counter, value) {
        Ok(()) => counter.0,
        Err(_) => usize::MAX,
    }
}

/// Is a value nested deeper than this? Reading a very deep value can use up the stack.
pub(crate) fn is_deeper_than(value: &Value, limit: usize) -> bool {
    let mut open = vec![(value, 0)];
    while let Some((value, depth)) = open.pop() {
        if depth > limit {
            return true;
        }
        match value {
            Value::Array(items) => open.extend(items.iter().map(|item| (item, depth + 1))),
            Value::Object(fields) => open.extend(fields.values().map(|item| (item, depth + 1))),
            _ => {}
        }
    }
    false
}

/// Reads a JSON object from an object or from a text.
///
/// # Example
///
/// `{"a": 1}` and the text `{"a": 1}` give the same object. A list, a number and a broken text give nothing.
#[must_use]
pub fn read_object(value: &Value) -> Option<JsonMap> {
    match value {
        Value::Object(fields) => Some(fields.clone()),
        Value::String(text) => serde_json::from_str(text).ok(),
        _ => None,
    }
}
