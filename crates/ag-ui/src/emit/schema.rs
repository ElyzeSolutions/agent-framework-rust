//! JSON schemas for the answer of a person. A screen can build a form from them.

use agent_framework_core::types::JsonMap;
use serde_json::{Value, json};

/// Names that say yes or no. An argument with such a name can only change in `editedArgs`.
const RESERVED: [&str; 3] = ["approved", "accepted", "editedArgs"];

/// The answer to an approval. With `arguments` the person can change them.
pub(crate) fn approval_schema(arguments: Option<&JsonMap>) -> Value {
    let mut properties = JsonMap::from_iter([
        (
            "approved".to_owned(),
            json!({"type": "boolean", "description": "Whether the requested tool call is approved."}),
        ),
        (
            "accepted".to_owned(),
            json!({"type": "boolean", "description": "Legacy alias for approved."}),
        ),
    ]);
    if let Some(arguments) = arguments {
        let mut edited = JsonMap::new();
        for (name, value) in arguments {
            let schema = schema_of(value);
            if !RESERVED.contains(&name.as_str()) {
                let mut described = schema.clone();
                described.insert(
                    "description".to_owned(),
                    format!("Optional edited value for the '{name}' tool argument.").into(),
                );
                properties.insert(name.clone(), described.into());
            }
            edited.insert(name.clone(), schema.into());
        }
        let names: Vec<&String> = arguments.keys().collect();
        properties.insert(
            "editedArgs".to_owned(),
            json!({
                "type": "object",
                "description": "Full replacement of the tool arguments. Not merged.",
                "properties": edited,
                "required": names,
                "additionalProperties": false,
            }),
        );
    }
    json!({
        "type": "object",
        "properties": properties,
        "anyOf": [{"required": ["approved"]}, {"required": ["accepted"]}],
        "additionalProperties": false,
    })
}

/// The answer to a list of steps.
pub(crate) fn steps_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "accepted": {
                "type": "boolean",
                "description": "Whether the proposed tool changes are approved.",
            },
            "steps": {
                "type": "array",
                "description": "The approved and rejected steps.",
                "items": {
                    "type": "object",
                    "properties": {
                        "description": {"type": "string"},
                        "status": {"type": "string", "enum": ["enabled", "disabled"]},
                    },
                    "required": ["description", "status"],
                    "additionalProperties": true,
                },
            },
        },
        "required": ["accepted"],
        "additionalProperties": false,
    })
}

/// A simple schema for a value like this one.
fn schema_of(value: &Value) -> JsonMap {
    let name = match value {
        Value::Null => return JsonMap::new(),
        Value::Bool(_) => "boolean",
        Value::Number(number) if number.is_f64() => "number",
        Value::Number(_) => "integer",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    };
    let mut schema = JsonMap::from_iter([("type".to_owned(), name.into())]);
    if value.is_object() {
        schema.insert("additionalProperties".to_owned(), true.into());
    }
    schema
}
