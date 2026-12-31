//! Messages of the framework become messages of Mistral.

use std::borrow::Cow;

use agent_framework_core::types::{
    Content, ContentKind, FunctionCall, FunctionResult, JsonMap, Letters, Message, spaced_json,
};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

/// Mistral takes only ids with exactly so many letters and digits.
const ID_LENGTH: usize = 9;

const CALLS: &str = "tool_calls";

pub(super) fn write<'a>(
    instructions: Option<String>,
    messages: impl Iterator<Item = &'a Message>,
) -> Vec<Value> {
    let system = |text: String| json!({"role": "system", "content": text});
    let mut out: Vec<_> = instructions.map(system).into_iter().collect();
    for message in messages {
        match message.role.as_str() {
            "system" => {
                let text = Some(message.text()).filter(|text| !text.is_empty());
                out.extend(text.map(system));
            }
            "user" => out.push(user(message)),
            "assistant" => {
                if let Some(turn) = assistant(message) {
                    add_turn(&mut out, turn);
                }
            }
            "tool" => out.extend(message.contents.iter().filter_map(tool)),
            role => tracing::warn!(role, "Skipping unsupported message role for Mistral"),
        }
    }
    out
}

fn user(message: &Message) -> Value {
    let mut chunks = Vec::new();
    let mut is_text = true;
    for content in &message.contents {
        let chunk = match &content.kind {
            ContentKind::Text(text) => Some(json!({"type": "text", "text": text.text})),
            ContentKind::Data(_) | ContentKind::Uri(_) => {
                let file = file(content);
                is_text &= file.is_none();
                file
            }
            _ => {
                let content = content.type_name();
                // Safe in a log: `content` is the name of a type.
                tracing::warn!(
                    content,
                    "Skipping unsupported user content type for Mistral"
                );
                None
            }
        };
        chunks.extend(chunk);
    }
    if is_text {
        json!({"role": "user", "content": message.text()})
    } else {
        json!({"role": "user", "content": chunks})
    }
}

/// An image, or the address of a PDF document. Mistral takes nothing else.
fn file(content: &Content) -> Option<Value> {
    let media = content.as_media()?;
    let is_address = matches!(content.kind, ContentKind::Uri(_));
    let kind = content.type_name();
    if media.uri.is_empty() {
        tracing::warn!(content = kind, "Skipping content for Mistral: missing uri");
        return None;
    }
    if matches!(content.has_top_level_media_type("image"), Ok(true)) {
        return Some(json!({"type": "image_url", "image_url": media.uri}));
    }
    let media_type = media.media_type.as_deref();
    if is_address && media_type == Some("application/pdf") {
        return Some(json!({"type": "document_url", "document_url": media.uri}));
    }
    tracing::warn!(
        content = kind,
        media_type,
        "Skipping unsupported content for Mistral"
    );
    None
}

/// Mistral refuses a message without a text and without a call, for example one with only a reasoning. So there is none for it.
fn assistant(message: &Message) -> Option<JsonMap> {
    let calls = message.contents.iter();
    let calls: Vec<_> = calls
        .filter_map(Content::as_function_call)
        .map(call)
        .collect();
    let text = Some(message.text()).filter(|text| !text.is_empty());
    if text.is_none() && calls.is_empty() {
        return None;
    }
    let mut out = JsonMap::new();
    out.insert("role".to_owned(), "assistant".into());
    out.insert("content".to_owned(), text.into());
    if !calls.is_empty() {
        out.insert(CALLS.to_owned(), calls.into());
    }
    Some(out)
}

/// Mistral refuses a call whose result does not follow directly. A history can have one message for each call of an answer, so what the
/// model says after an open call joins the message of that call.
fn add_turn(out: &mut Vec<Value>, turn: JsonMap) {
    let last = out.last_mut().and_then(Value::as_object_mut);
    let Some(open) = last.filter(|last| last.contains_key(CALLS)) else {
        out.push(turn.into());
        return;
    };
    for (key, value) in turn {
        match (open.get_mut(&key), value) {
            (_, Value::Null) => {}
            (Some(Value::Array(known)), Value::Array(mut more)) => known.append(&mut more),
            (Some(Value::String(known)), Value::String(more)) if key == "content" => {
                known.push('\n');
                known.push_str(&more);
            }
            (Some(Value::Null) | None, more) => {
                open.insert(key, more);
            }
            _ => {}
        }
    }
}

fn call(call: &FunctionCall) -> Value {
    let arguments = call.arguments.as_ref().map(serde_json::to_value);
    let arguments = arguments.and_then(Result::ok);
    json!({
        "id": tool_call_id(&call.call_id),
        "type": "function",
        "function": {"name": call.name, "arguments": arguments.unwrap_or_else(|| "{}".into())},
        "index": 0,
    })
}

fn tool(content: &Content) -> Option<Value> {
    let result = content.as_function_result()?;
    let mut out = json!({
        "role": "tool",
        "content": result_text(result),
        "tool_call_id": tool_call_id(&result.call_id),
    });
    let name = content.additional_properties.get("name");
    if let (Some(out), Some(name)) = (out.as_object_mut(), name.filter(|name| name.is_string())) {
        out.insert("name".to_owned(), name.clone());
    }
    Some(out)
}

fn result_text(result: &FunctionResult) -> String {
    let items = result.items.as_deref().unwrap_or_default();
    if items.is_empty() {
        return match &result.result {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(text)) => text.clone(),
            Some(other) => spaced_json(other, Letters::Unicode, false),
        };
    }
    if items.iter().any(|item| item.as_media().is_some()) {
        tracing::warn!(
            "Mistral does not support rich content (images, audio) in tool results. Rich content items will be omitted."
        );
    }
    let texts: Vec<_> = items.iter().filter_map(Content::as_text).collect();
    texts.join("\n")
}

/// The id of a call in the form of Mistral. A conversation can begin at another provider, and its ids are longer.
///
/// The same id always becomes the same one, so a call and its result still belong together.
fn tool_call_id(id: &str) -> Cow<'_, str> {
    if id.len() == ID_LENGTH && id.bytes().all(|letter| letter.is_ascii_alphanumeric()) {
        return id.into();
    }
    let hash = Sha256::digest(id);
    let letters = hash.iter().flat_map(|byte| [byte >> 4, byte & 15]);
    let letters = letters.filter_map(|digit| char::from_digit(digit.into(), 16));
    letters.take(ID_LENGTH).collect::<String>().into()
}
