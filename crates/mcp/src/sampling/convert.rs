//! Requests and answers of a model as JSON of the protocol.

use std::num::NonZeroU32;

use agent_framework_core::types::{
    ChatResponse, Content, ContentKind, JsonMap, Message, Result, Role,
};
use agent_framework_core::{ChatOptions, Instructions, Tool, ToolChoice};
use serde_json::{Value, json};

use crate::result::message_contents;

/// The messages and options for the client of the program.
pub(super) fn request(
    request: &JsonMap,
    max_tokens: Option<NonZeroU32>,
) -> Result<(Vec<Message>, ChatOptions)> {
    let list = |key| request.get(key).and_then(Value::as_array);
    let mut messages = Vec::new();
    for message in list("messages").into_iter().flatten() {
        let role = match message.get("role").and_then(Value::as_str) {
            Some("assistant") => Role::ASSISTANT,
            _ => Role::USER,
        };
        let contents = message.get("content").map(message_contents).transpose()?;
        messages.push(Message::new(role, contents.unwrap_or_default()));
    }
    let asked = request.get("maxTokens").and_then(Value::as_u64);
    let asked = asked.map(|tokens| u32::try_from(tokens).unwrap_or(u32::MAX));
    let limit = max_tokens.map(NonZeroU32::get);
    let mode = request
        .get("toolChoice")
        .and_then(|choice| choice.get("mode"));
    let options = ChatOptions {
        instructions: text(request, "systemPrompt").map(Instructions::from),
        tools: list("tools")
            .into_iter()
            .flatten()
            .filter_map(tool)
            .collect(),
        tool_choice: match mode.and_then(Value::as_str) {
            Some("auto") => Some(ToolChoice::AUTO),
            Some("required") => Some(ToolChoice::REQUIRED),
            Some("none") => Some(ToolChoice::NONE),
            _ => None,
        },
        temperature: request.get("temperature").and_then(Value::as_f64),
        // Without a number of the server the limit of the program counts.
        max_tokens: match (asked, limit) {
            (Some(asked), Some(limit)) => Some(asked.min(limit)),
            (asked, limit) => asked.or(limit),
        },
        stop: list("stopSequences").map(|texts| {
            let texts = texts.iter().filter_map(Value::as_str);
            texts.map(str::to_owned).collect()
        }),
        ..ChatOptions::default()
    };
    Ok((messages, options))
}

fn text<'a>(json: &'a JsonMap, key: &str) -> Option<&'a str> {
    json.get(key)?.as_str()
}

/// A tool that only the server can run. The model may call it, and the call goes back to the server.
fn tool(tool: &Value) -> Option<Tool> {
    let tool = tool.as_object()?;
    let schema = tool.get("inputSchema").cloned().unwrap_or_default();
    let description = text(tool, "description").unwrap_or_default();
    Some(Tool::declaration(text(tool, "name")?, description, schema))
}

/// The answer for the server. Calls of tools win over text.
pub(super) fn answer(answer: &ChatResponse) -> Result<JsonMap, &'static str> {
    if answer.messages.is_empty() {
        return Err("Failed to get chat message content.");
    }
    let contents = answer.messages.iter().flat_map(|message| &message.contents);
    let blocks: Vec<Value> = contents.filter_map(block).collect();
    let is_a = |block: &&Value, kind: &str| block.get("type").and_then(Value::as_str) == Some(kind);
    let calls: Vec<Value> = blocks
        .iter()
        .filter(|block| is_a(block, "tool_use"))
        .cloned()
        .collect();
    let mut result = JsonMap::new();
    result.insert("role".into(), "assistant".into());
    let model = answer.model.as_deref().unwrap_or("unknown");
    result.insert("model".into(), model.into());
    if calls.is_empty() {
        let first = blocks
            .into_iter()
            .find(|block| is_a(&block, "text") || is_a(&block, "image"))
            .ok_or("Failed to get right content types from the response.")?;
        result.insert("content".into(), first);
    } else {
        result.insert("content".into(), Value::Array(calls));
        result.insert("stopReason".into(), "toolUse".into());
    }
    Ok(result)
}

/// A content as a block of the protocol. `None`: the protocol has no block for it.
pub(crate) fn block(content: &Content) -> Option<Value> {
    let property = |key: &str, default: &str| {
        let value = content.additional_properties.get(key);
        value.and_then(Value::as_str).unwrap_or(default).to_owned()
    };
    match &content.kind {
        ContentKind::Text(text) => Some(json!({ "type": "text", "text": text.text })),
        ContentKind::FunctionCall(call) if !call.call_id.is_empty() && !call.name.is_empty() => {
            Some(json!({
                "type": "tool_use",
                "id": call.call_id,
                "name": call.name,
                "input": call.arguments_map(),
            }))
        }
        ContentKind::Data(media) => {
            let media_type = media.media_type.as_deref()?;
            let data = content.base64_data().ok()??;
            match media_type.split('/').next()? {
                kind @ ("image" | "audio") => {
                    Some(json!({ "type": kind, "data": data, "mimeType": media_type }))
                }
                "application" => Some(json!({
                    "type": "resource",
                    "resource": {
                        "uri": property("uri", "af://binary"),
                        "mimeType": media_type,
                        "blob": data,
                    },
                })),
                _ => None,
            }
        }
        ContentKind::Uri(media) => {
            let mut link = json!({
                "type": "resource_link",
                "uri": media.uri,
                "name": property("name", "Unknown"),
            });
            if let (Some(link), Some(media_type)) = (link.as_object_mut(), &media.media_type) {
                link.insert("mimeType".into(), media_type.as_str().into());
            }
            Some(link)
        }
        _ => None,
    }
}

/// The blocks of a message.
#[must_use]
pub fn message_blocks(message: &Message) -> Vec<Value> {
    message.contents.iter().filter_map(block).collect()
}
