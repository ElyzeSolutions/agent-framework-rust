//! The messages of a conversation in the form of the service of OpenAI.

use agent_framework_core::types::{
    Arguments, Content, ContentKind, FunctionResult, JsonMap, Message, Role, get_property,
};
use serde_json::{Value, json};

use crate::Refusal;
use crate::input::read_part;
use crate::json::Json as _;

/// The roles that a message of a conversation can have.
const ROLES: [&str; 8] = [
    "unknown",
    "user",
    "assistant",
    "system",
    "critic",
    "discriminator",
    "developer",
    "tool",
];

fn invalid(text: String) -> Refusal {
    Refusal::detail(http::StatusCode::BAD_REQUEST, text)
}

/// Reads the messages that a caller adds. When one has a mistake, none is added.
pub(super) fn read_items(items: &[Value]) -> Result<Vec<Message>, Refusal> {
    items.iter().map(read_item).collect()
}

fn read_item(item: &Value) -> Result<Message, Refusal> {
    let role = match item.at("role") {
        Value::Null => "user",
        Value::String(role) => role.as_str(),
        _ => "",
    };
    if !ROLES.contains(&role) {
        return Err(invalid(format!(
            "Conversation message has unsupported role '{role}'"
        )));
    }
    let contents = match item.at("content") {
        Value::String(text) => vec![Content::text(text)],
        Value::Array(parts) => parts.iter().filter_map(read_part).collect(),
        _ => Vec::new(),
    };
    if contents.is_empty() {
        let text = "Conversation message did not contain any supported content";
        return Err(invalid(text.to_owned()));
    }
    Ok(Message::new(Role::from(role.to_owned()), contents))
}

/// The items of one message: the message itself, then its calls, then its results. The number is its place in the conversation.
pub(super) fn show_message(place: usize, message: &Message) -> Vec<Value> {
    let id = format!("item_{place}");
    let mut parts = Vec::new();
    let mut calls = Vec::new();
    let mut results = Vec::new();
    for content in &message.contents {
        if let Some(part) = show_part(content) {
            parts.push(part);
            continue;
        }
        match &content.kind {
            ContentKind::FunctionCall(call)
                if !call.call_id.is_empty() && !call.name.is_empty() =>
            {
                calls.push(json!({
                    "id": format!("{id}_call_{}", call.call_id),
                    "type": "function_call",
                    "call_id": call.call_id,
                    "name": call.name,
                    "arguments": arguments(call.arguments.as_ref()),
                    "status": "completed",
                }));
            }
            ContentKind::FunctionResult(result) if !result.call_id.is_empty() => {
                results.push(json!({
                    "id": format!("{id}_result_{}", result.call_id),
                    "type": "function_call_output",
                    "call_id": result.call_id,
                    "output": output(result),
                    "status": "completed",
                }));
            }
            _ => {}
        }
    }
    let mut items = Vec::new();
    if !parts.is_empty() {
        items.push(json!({
            "id": id,
            "type": "message",
            "role": message.role,
            "content": parts,
            "status": "completed",
        }));
    }
    items.extend(calls);
    items.extend(results);
    items
}

fn arguments(arguments: Option<&Arguments>) -> String {
    match arguments {
        None => String::new(),
        Some(Arguments::Text(text)) => text.clone(),
        Some(Arguments::Map(map)) => Value::Object(map.clone()).to_string(),
    }
}

fn output(result: &FunctionResult) -> String {
    match &result.result {
        Some(Value::String(text)) => text.clone(),
        Some(value) => value.to_string(),
        None if !result.text().is_empty() => result.text().to_owned(),
        None => result.exception.clone().unwrap_or_default(),
    }
}

/// A value in the space of the service of OpenAI, or the older one beside it.
fn own<'a>(properties: &'a JsonMap, key: &str, old: &str) -> Option<&'a str> {
    let value = get_property(properties, "openai", key).or_else(|| properties.get(old));
    value.and_then(Value::as_str)
}

/// One part of a message. A call, a result and all that the form does not know give nothing.
pub(super) fn show_part(content: &Content) -> Option<Value> {
    if let ContentKind::Text(text) = &content.kind {
        return Some(if content.is_refusal() {
            json!({ "type": "refusal", "refusal": text.text })
        } else {
            json!({ "type": "text", "text": text.text })
        });
    }
    let (address, address_name, name) = match &content.kind {
        ContentKind::Data(media) | ContentKind::Uri(media) => {
            (&media.uri, "file_url", media.name.as_deref())
        }
        ContentKind::HostedFile(file) => (&file.file_id, "file_id", file.name.as_deref()),
        _ => return None,
    };
    let properties = &content.additional_properties;
    let detail = own(properties, "image_detail", "detail");
    let is_image = match own(properties, "content_type", "openai_content_type") {
        Some(kind) => kind == "input_image",
        None => content
            .media_type()
            .is_some_and(|kind| kind.starts_with("image/")),
    };
    if is_image {
        let known = ["low", "high", "auto", "original"];
        let detail = detail.filter(|detail| known.contains(detail));
        let detail = detail.unwrap_or("auto");
        let address_name = if address_name == "file_url" {
            "image_url"
        } else {
            address_name
        };
        return Some(json!({ "type": "input_image", address_name: address, "detail": detail }));
    }
    let name = name.or_else(|| properties.get("filename").and_then(Value::as_str));
    let detail = detail.filter(|detail| ["low", "high", "auto"].contains(detail));
    Some(json!({ "type": "input_file", address_name: address, "filename": name, "detail": detail }))
}
