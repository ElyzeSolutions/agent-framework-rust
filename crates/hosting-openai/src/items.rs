//! The input of a request as items that a caller can read again.

use agent_framework_core::types::{JsonMap, Message, Role};
use agent_framework_hosting::new_id;
use serde_json::{Value, json};

use crate::responses::messages_from_responses_input;

/// Turns an input that was read without a mistake into items. Each one gets a new id: the caller does not choose it.
pub(crate) fn input_items(input: &Value) -> Vec<Value> {
    let mut items = Vec::new();
    let mut loose = Vec::new();
    let flush = |loose: &mut Vec<Value>, items: &mut Vec<Value>| {
        if !loose.is_empty() {
            items.push(message("user", &std::mem::take(loose)));
        }
    };
    let list = match input {
        Value::String(text) => return vec![message("user", &[text_part("user", text)])],
        Value::Array(list) => list,
        _ => return Vec::new(),
    };
    for item in list {
        let Some(fields) = item.as_object() else {
            continue;
        };
        let kind = fields.get("type").and_then(Value::as_str);
        match kind {
            Some("message") | None => {
                flush(&mut loose, &mut items);
                items.push(message_item(fields));
            }
            Some(kind @ ("function_call" | "function_call_output" | "mcp_approval_response")) => {
                flush(&mut loose, &mut items);
                items.push(own_item(kind, fields));
            }
            Some("executor_action") => {}
            Some(_) => loose.push(item.clone()),
        }
    }
    flush(&mut loose, &mut items);
    items
}

fn text_part(role: &str, text: &str) -> Value {
    if role == "assistant" {
        json!({"type": "output_text", "text": text, "annotations": []})
    } else {
        json!({"type": "input_text", "text": text})
    }
}

fn message(role: &str, content: &[Value]) -> Value {
    json!({
        "id": new_id("msg"),
        "type": "message",
        "role": role,
        "status": "completed",
        "content": content,
    })
}

fn message_item(fields: &JsonMap) -> Value {
    let role = fields.get("role").and_then(Value::as_str).unwrap_or("user");
    let content = match fields.get("content") {
        Some(Value::String(text)) => vec![text_part(role, text)],
        Some(Value::Array(parts)) => parts.clone(),
        _ => Vec::new(),
    };
    message(role, &content)
}

fn own_item(kind: &str, fields: &JsonMap) -> Value {
    let prefix = match kind {
        "function_call" => "fc",
        "function_call_output" => "fcout",
        _ => "approval",
    };
    let mut fields = fields.clone();
    fields.insert("id".to_owned(), Value::from(new_id(prefix)));
    fields.insert("status".to_owned(), Value::from("completed"));
    Value::Object(fields)
}

/// The id of an item.
pub(crate) fn id_of(item: &Value) -> &str {
    item.get("id").and_then(Value::as_str).unwrap_or_default()
}

/// The items of a conversation as messages. An item that is only a note for a person, for example the work of a provider, has no
/// message.
pub(crate) fn messages_of<'a>(items: impl IntoIterator<Item = &'a Value>) -> Vec<Message> {
    let mut messages: Vec<Message> = Vec::new();
    for item in items {
        let is_message = matches!(
            item.get("type").and_then(Value::as_str),
            Some("message" | "function_call" | "function_call_output")
        );
        if !is_message {
            continue;
        }
        let read = messages_from_responses_input(&Value::Array(vec![item.clone()]));
        for message in read.unwrap_or_default() {
            // The calls of one turn are one message for the model.
            let is_call = |message: &Message| {
                let mut contents = message.contents.iter();
                contents.any(|content| content.as_function_call().is_some())
            };
            match messages.last_mut() {
                Some(last)
                    if message.role == Role::ASSISTANT
                        && last.role == Role::ASSISTANT
                        && is_call(&message) =>
                {
                    last.contents.extend(message.contents);
                }
                _ => messages.push(message),
            }
        }
    }
    messages
}
