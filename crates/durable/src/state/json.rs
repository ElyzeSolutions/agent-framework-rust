//! Small steps through JSON. An error names the place and never the value, because the value can be private.

use agent_framework_core::types::{JsonMap, Result};
use serde_json::Value;

use crate::invalid;

/// The reader of JSON goes no deeper, and a state that nobody can read again would end the conversation.
const DEEPEST: usize = 127;

/// Whether a program can read the text of this value again.
pub(crate) fn is_readable(value: &JsonMap) -> bool {
    fn fits(value: &Value, rest: usize) -> bool {
        match value {
            Value::Array(items) => rest > 0 && items.iter().all(|item| fits(item, rest - 1)),
            Value::Object(items) => rest > 0 && items.values().all(|item| fits(item, rest - 1)),
            _ => true,
        }
    }
    value.values().all(|value| fits(value, DEEPEST - 1))
}

pub(crate) fn object<'a>(value: &'a Value, name: &str) -> Result<&'a JsonMap> {
    value
        .as_object()
        .ok_or_else(|| invalid(format!("{name} must be a JSON object.")))
}

pub(crate) fn array<'a>(value: &'a Value, name: &str) -> Result<&'a [Value]> {
    match value {
        Value::Array(items) => Ok(items),
        _ => Err(invalid(format!("{name} must be a JSON array."))),
    }
}

/// The value of a field that must be there.
pub(super) fn required<'a>(map: &'a JsonMap, field: &str, name: &str) -> Result<&'a Value> {
    map.get(field)
        .ok_or_else(|| invalid(format!("{name} requires {field}.")))
}

/// Checks that these fields are texts when they are there.
pub(super) fn texts(map: &JsonMap, fields: &[&str], name: &str) -> Result<()> {
    for field in fields {
        if map.get(*field).is_some_and(|value| !value.is_string()) {
            return Err(invalid(format!(
                "{name}.{field} must be a string when present."
            )));
        }
    }
    Ok(())
}

/// Checks that a field is an object when it is there.
pub(super) fn optional_object(map: &JsonMap, field: &str, name: &str) -> Result<()> {
    match map.get(field) {
        Some(value) => object(value, &format!("{name}.{field}")).map(|_| ()),
        None => Ok(()),
    }
}

/// A field that must be one of these names.
pub(super) fn one_of<'a>(value: Option<&'a Value>, names: &[&str], name: &str) -> Result<&'a str> {
    (value.and_then(Value::as_str))
        .filter(|found| names.contains(found))
        .ok_or_else(|| invalid(format!("{name} is missing or unsupported.")))
}
