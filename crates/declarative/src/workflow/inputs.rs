//! The inputs of a workflow as a JSON schema.

use agent_framework_core::types::JsonMap;
use serde_json::json;

use crate::value::{Record, Value};

/// Each input is a map with `type`, `description`, `default`, `enum` and `required`, or only the name of a type.
pub(super) fn schema(inputs: &Record) -> JsonMap {
    let mut properties = JsonMap::new();
    let mut required = Vec::new();
    for (name, input) in inputs.iter() {
        let mut property = JsonMap::new();
        let mut is_required = true;
        if let Value::Record(input) = input {
            let kind = input.get("type").map_or_default(Value::to_text);
            let kind = if kind.is_empty() { "string" } else { &kind };
            property.insert("type".to_owned(), known_type(kind).unwrap_or(kind).into());
            for field in ["description", "default", "enum"] {
                if let Some(value) = input.get(field) {
                    property.insert(field.to_owned(), value.to_json());
                }
            }
            is_required = input.get("required").is_none_or(Value::is_truthy);
        } else {
            let kind = input.to_text();
            let kind = known_type(&kind).filter(|kind| !matches!(*kind, "array" | "object"));
            property.insert("type".to_owned(), kind.unwrap_or("string").into());
        }
        if is_required {
            required.push(name.to_owned());
        }
        properties.insert(name.to_owned(), property.into());
    }
    let mut schema = JsonMap::from_iter([
        ("type".to_owned(), json!("object")),
        ("properties".to_owned(), properties.into()),
    ]);
    if !required.is_empty() {
        schema.insert("required".to_owned(), json!(required));
    }
    schema
}

/// The name of a type in a JSON schema. Python names count, too.
fn known_type(name: &str) -> Option<&'static str> {
    Some(match name {
        "string" | "str" => "string",
        "integer" | "int" => "integer",
        "number" | "float" => "number",
        "boolean" | "bool" => "boolean",
        "array" | "list" => "array",
        "object" | "dict" => "object",
        _ => return None,
    })
}
