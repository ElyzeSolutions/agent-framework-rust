//! The form in which messages of the client are stored.

use agent_framework_core::types::{JsonMap, Result};
use serde_json::{Value, json};

use super::inbound::calls_field;
use super::media::{is_medium, part_type, stored_medium};
use super::role::protocol_role;
use crate::ids::new_id;
use crate::json::{text_of, written};

/// Brings messages into one form: each has an id, a known role, `content`, and the usual names of the fields.
///
/// A list of texts becomes one text. A medium becomes a `binary` part. Arguments of calls become a text.
///
/// # Errors
///
/// A medium has a media type that is not a text.
pub fn messages_to_snapshot(messages: Vec<JsonMap>) -> Result<Vec<JsonMap>> {
    messages.into_iter().map(to_snapshot).collect()
}

/// The same for one message.
pub(crate) fn to_snapshot(mut message: JsonMap) -> Result<JsonMap> {
    message.entry("id").or_insert_with(|| new_id().into());
    let content = stored_content(message.remove("content").unwrap_or_default())?;
    message.insert("content".to_owned(), content);
    let calls = calls_field(&message).and_then(|name| message.get_mut(name));
    for call in calls.and_then(Value::as_array_mut).into_iter().flatten() {
        let function = call.get_mut("function");
        if let Some(arguments) = function.and_then(|function| function.get_mut("arguments")) {
            match arguments {
                Value::String(_) => {}
                Value::Null => *arguments = "".into(),
                other => *other = written(other).into(),
            }
        }
    }
    let role = protocol_role(message.get("role"));
    message.insert("role".to_owned(), role.into());
    if role == "tool" {
        rename(&mut message, "tool_call_id", "toolCallId");
        message.entry("toolCallId").or_insert_with(|| "".into());
    }
    if role == "reasoning" {
        rename(&mut message, "encrypted_value", "encryptedValue");
    }
    Ok(message)
}

pub(crate) fn rename(message: &mut JsonMap, old: &str, new: &str) {
    if let Some(value) = message.remove(old) {
        message.insert(new.to_owned(), value);
    }
}

fn stored_content(content: Value) -> Result<Value> {
    let items = match content {
        Value::Null => return Ok("".into()),
        Value::Array(items) => items,
        other => return Ok(other),
    };
    let mut only_text = true;
    let mut text = String::new();
    let mut parts = Vec::with_capacity(items.len());
    for item in items {
        let Value::Object(mut part) = item else {
            let item = text_of(&item);
            text.push_str(&item);
            parts.push(json!({"type": "text", "text": item}));
            continue;
        };
        let mut kind = part_type(&part);
        if let Some(short) = kind.strip_prefix("input_")
            && (short == "text" || short == "image")
        {
            kind = short.to_owned();
            part.insert("type".to_owned(), kind.as_str().into());
        }
        if kind == "text" {
            text.push_str(&part.get("text").map_or_else(String::new, text_of));
        } else {
            only_text = false;
            if is_medium(&kind) {
                parts.push(stored_medium(&part)?);
                continue;
            }
        }
        add_media_type(&mut part);
        if let Some(Value::Object(source)) = part.get_mut("source") {
            add_media_type(source);
        }
        parts.push(part.into());
    }
    Ok(if only_text { text.into() } else { parts.into() })
}

fn add_media_type(fields: &mut JsonMap) {
    if let Some(name) = fields.get("mime_type").cloned() {
        fields.entry("mimeType").or_insert(name);
    }
}
