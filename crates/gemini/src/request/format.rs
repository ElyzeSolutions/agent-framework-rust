//! The form of the answer.

use agent_framework_core::ResponseFormat;
use agent_framework_core::types::JsonMap;
use serde_json::Value;

/// A map with one of these fields can be a JSON schema.
const KEYWORDS: [&str; 10] = [
    "$defs",
    "additionalProperties",
    "allOf",
    "anyOf",
    "enum",
    "items",
    "oneOf",
    "properties",
    "required",
    "type",
];
const TYPES: [&str; 7] = [
    "array", "boolean", "integer", "null", "number", "object", "string",
];

/// Whether the answer must be JSON, and its schema.
pub(super) enum Form {
    Free,
    Json(Option<Value>),
}

pub(super) fn read(format: Option<&ResponseFormat>) -> Form {
    match format {
        None | Some(ResponseFormat::Text) => Form::Free,
        Some(ResponseFormat::JsonObject) => Form::Json(None),
        Some(ResponseFormat::JsonSchema(format)) => Form::Json(Some(Value::clone(&format.schema))),
        Some(ResponseFormat::Other(map)) if is_text(map) => Form::Free,
        Some(ResponseFormat::Other(map)) => Form::Json(schema(map).cloned().map(Into::into)),
    }
}

/// The form of other providers for an answer without rules.
fn is_text(map: &JsonMap) -> bool {
    map.len() == 1 && map.get("type").and_then(Value::as_str) == Some("text")
}

/// Finds the schema in the forms that other providers use, or in a map that is a schema itself.
fn schema(map: &JsonMap) -> Option<&JsonMap> {
    if let Some(found) = object(map, "format").and_then(schema) {
        return Some(found);
    }
    let named = object(map, "json_schema").and_then(|section| object(section, "schema"));
    named
        .or_else(|| object(map, "schema"))
        .or_else(|| is_schema(map).then_some(map))
}

fn object<'a>(map: &'a JsonMap, name: &str) -> Option<&'a JsonMap> {
    map.get(name)?.as_object()
}

fn is_schema(map: &JsonMap) -> bool {
    let is_type = |name: &Value| name.as_str().is_some_and(|name| TYPES.contains(&name));
    KEYWORDS.iter().any(|name| map.contains_key(*name))
        && match map.get("type") {
            None | Some(Value::Null) => true,
            Some(Value::Array(types)) => types.iter().all(is_type),
            Some(name) => is_type(name),
        }
}
