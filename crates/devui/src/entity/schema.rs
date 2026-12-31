//! The form of the input of a workflow.

use agent_framework_workflows::DataType;
use serde_json::{Value, json};

/// Where a type stands in the choice of the type for the text field of the screen.
fn find_message(kind: &DataType) -> Option<DataType> {
    match kind {
        DataType::Named(name) if name == "message" => Some(kind.clone()),
        DataType::List(item) if matches!(&**item, DataType::Named(name) if name == "message") => {
            Some(kind.clone())
        }
        DataType::OneOf(members) => {
            let mut found = members.iter().filter_map(find_message);
            let first = found.next()?;
            if matches!(first, DataType::List(_)) {
                return Some(first);
            }
            // A list takes several messages, so it is better than one message.
            let list = found.find(|kind| matches!(kind, DataType::List(_)));
            Some(list.unwrap_or(first))
        }
        _ => None,
    }
}

fn has_message(kind: &DataType) -> bool {
    match kind {
        DataType::Named(name) => name == "message",
        DataType::List(inner) | DataType::Map(inner) => has_message(inner),
        DataType::OneOf(members) => members.iter().any(has_message),
        _ => false,
    }
}

/// The single types of a union.
fn members(kind: &DataType) -> Vec<&DataType> {
    match kind {
        DataType::OneOf(all) => all.iter().flat_map(members).collect(),
        one => vec![one],
    }
}

/// Chooses the type that a person can type most easily: messages, then a text, then an object, then the first one.
#[must_use]
pub fn select_input_type(kinds: &[DataType]) -> Option<DataType> {
    if let Some(kind) = kinds.iter().find_map(find_message) {
        return Some(kind);
    }
    if kinds.iter().any(has_message) {
        return Some(DataType::named("message"));
    }
    let all: Vec<&DataType> = kinds.iter().flat_map(members).collect();
    let text = all
        .iter()
        .find(|kind| matches!(kind, DataType::Named(name) if name == "string"));
    let object = || {
        let mut all = all.iter();
        all.find(|kind| matches!(kind, DataType::Map(_)))
    };
    let chosen = text.or_else(object).or_else(|| all.first());
    chosen.map(|kind| DataType::clone(kind))
}

/// The JSON schema of a type. The screen makes a field for each part of it.
#[must_use]
pub fn input_schema(kind: &DataType) -> Value {
    match kind {
        DataType::Named(name) => match name.as_ref() {
            simple @ ("string" | "integer" | "number" | "boolean" | "null") => {
                json!({ "type": simple })
            }
            // With these two fields the screen shows the same text field as for an agent.
            "message" => json!({
                "type": "object",
                "properties": {
                    "role": { "type": "string", "default": "user" },
                    "text": { "type": "string" },
                },
                "required": ["text"],
            }),
            other => json!({ "type": "string", "description": format!("Input type: {other}") }),
        },
        // The text becomes the only message of the list.
        DataType::List(item) if matches!(&**item, DataType::Named(name) if name == "message") => {
            json!({ "type": "string" })
        }
        DataType::List(item) => json!({ "type": "array", "items": input_schema(item) }),
        DataType::Map(value) if **value == DataType::Any => json!({ "type": "object" }),
        DataType::Map(value) => {
            json!({ "type": "object", "additionalProperties": input_schema(value) })
        }
        DataType::OneOf(kinds) => {
            let kind = select_input_type(kinds);
            kind.map_or_else(|| json!({ "type": "string" }), |kind| input_schema(&kind))
        }
        _ => json!({ "type": "string" }),
    }
}
