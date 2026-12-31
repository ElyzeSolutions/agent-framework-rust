//! Messages and instructions as JSON for the latest conventions.

use agent_framework_core::Instructions;
use agent_framework_core::types::{Arguments, Content, ContentKind, DataUri, Message};
use serde_json::{Value, json};

/// One part of a message.
pub(crate) fn part(content: &Content) -> Value {
    match &content.kind {
        ContentKind::Text(text) => json!({"type": "text", "content": text.text}),
        ContentKind::Reasoning(reasoning) => {
            json!({"type": "reasoning", "content": reasoning.text})
        }
        ContentKind::Uri(media) => json!({
            "type": "uri",
            "uri": media.uri,
            "mime_type": media.media_type,
            "modality": modality(media.media_type.as_deref()),
        }),
        ContentKind::Data(media) => json!({
            "type": "blob",
            "content": DataUri::parse(&media.uri).map_or("", |data| data.payload),
            "mime_type": media.media_type,
            "modality": modality(media.media_type.as_deref()),
        }),
        ContentKind::FunctionCall(call) => json!({
            "type": "tool_call",
            "id": call.call_id,
            "name": call.name,
            "arguments": arguments(call.arguments.as_ref()),
        }),
        ContentKind::FunctionResult(result) => json!({
            "type": "tool_call_response",
            "id": result.call_id,
            "response": response(result.result.as_ref()),
        }),
        // The conventions allow any other part that has a type.
        _ => Value::Object(content.to_json()),
    }
}

/// The part of a media type before the slash.
fn modality(media_type: Option<&str>) -> Option<String> {
    let modality = media_type?.split('/').next()?;
    Some(modality.trim().to_ascii_lowercase())
}

/// The arguments as they came: a text or an object.
pub(crate) fn arguments(arguments: Option<&Arguments>) -> Value {
    match arguments {
        Some(Arguments::Text(text)) => Value::from(text.as_str()),
        Some(Arguments::Map(map)) => Value::Object(map.clone()),
        None => Value::Null,
    }
}

/// The value of a result. Without one it is an empty text.
pub(crate) fn response(result: Option<&Value>) -> Value {
    result.cloned().unwrap_or_else(|| Value::from(""))
}

/// Messages as one JSON text. The reason of the end goes into the last one.
pub(crate) fn messages<'a>(
    messages: impl IntoIterator<Item = &'a Message>,
    finish_reason: Option<&str>,
) -> String {
    let write = |message: &Message| {
        let parts: Vec<Value> = message.contents.iter().map(part).collect();
        json!({"role": message.role.as_str(), "parts": parts})
    };
    let mut all: Vec<Value> = messages.into_iter().map(write).collect();
    if let (Some(Value::Object(last)), Some(reason)) = (all.last_mut(), finish_reason) {
        // The conventions have the singular here.
        let reason = if reason == "tool_calls" {
            "tool_call"
        } else {
            reason
        };
        last.insert("finish_reason".to_owned(), reason.into());
    }
    Value::Array(all).to_string()
}

/// The texts of instructions. A part in the form of a service gives only its `text`: the rest can be data of the service.
pub(crate) fn instruction_texts(instructions: Option<&Instructions>) -> Vec<String> {
    match instructions {
        Some(Instructions::Text(text)) if !text.is_empty() => vec![text.clone()],
        Some(Instructions::Parts(parts)) => {
            let texts = parts
                .iter()
                .filter_map(|part| part.as_str().or_else(|| part.get("text")?.as_str()));
            texts.map(str::to_owned).collect()
        }
        _ => Vec::new(),
    }
}

/// Instructions as one JSON text.
pub(crate) fn instructions(texts: &[String]) -> String {
    let parts = texts
        .iter()
        .map(|text| json!({"type": "text", "content": text}));
    Value::from_iter(parts).to_string()
}
