//! Messages of the model in a row.
//!
//! The service refuses a call whose result does not follow directly. A history can have one message for each call of an answer, so
//! what the model says after an open call joins the message of that call.

use agent_framework_core::types::JsonMap;
use serde_json::{Value, json};

use super::messages::REASONING;

/// Adds one message of the request. `reasoning_field` is the field in which this service has the reasoning of the model as a text.
pub(super) fn add(out: &mut Vec<Value>, message: JsonMap, reasoning_field: Option<&str>) {
    let is_model = |message: &JsonMap| message.get("role") == Some(&"assistant".into());
    let last = out.last_mut().and_then(Value::as_object_mut);
    // The result of each call comes later, so here the calls are open.
    let open =
        last.filter(|last| is_model(last) && last.contains_key("tool_calls") && is_model(&message));
    match open {
        Some(open) => join(open, message, reasoning_field),
        None => out.push(message.into()),
    }
}

fn join(open: &mut JsonMap, message: JsonMap, reasoning_field: Option<&str>) {
    for (key, value) in message {
        let known = open.get_mut(&key).filter(|known| !known.is_null());
        let Some(known) = known else {
            open.insert(key, value);
            continue;
        };
        let is_reasoning = key == REASONING || Some(key.as_str()) == reasoning_field;
        match (key.as_str(), known, value) {
            ("content", known, value) => add_content(known, value),
            ("tool_calls", Value::Array(known), Value::Array(mut more)) => known.append(&mut more),
            // Two messages of one answer can have the same reasoning.
            (_, known, value) if is_reasoning && *known == value => {}
            (_, Value::Array(known), Value::Array(mut more)) if is_reasoning => {
                known.append(&mut more);
            }
            (_, Value::String(known), Value::String(more)) if is_reasoning || key == "refusal" => {
                add_text(known, &more);
            }
            // The role and the name are the ones of the first message.
            _ => {}
        }
    }
}

fn add_text(known: &mut String, more: &str) {
    if !known.is_empty() && !more.is_empty() {
        known.push('\n');
    }
    known.push_str(more);
}

/// The content is a text or a list of parts.
fn add_content(known: &mut Value, more: Value) {
    if let (Value::String(known), Value::String(more)) = (&mut *known, &more) {
        add_text(known, more);
        return;
    }
    let mut parts = into_parts(known.take());
    parts.extend(into_parts(more));
    *known = parts.into();
}

fn into_parts(content: Value) -> Vec<Value> {
    match content {
        Value::Null => Vec::new(),
        Value::Array(parts) => parts,
        text => vec![json!({"type": "text", "text": text})],
    }
}
