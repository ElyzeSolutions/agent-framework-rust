//! Messages of the framework become messages of the protocol.

use std::collections::HashSet;

use agent_framework_core::types::{Arguments, Content, ContentKind, JsonMap, Message, Result};
use serde_json::{Value, json};

use super::host_payload::{
    HOST_PAYLOAD_OMITTED, host_fields, host_payload, host_payload_size, model_form, model_items,
    repair_model_items, screen_form, stored_form, within_limit,
};
use super::media::write_medium;
use super::role::{protocol_role, role_of};
use super::split::split;
use crate::ids::new_id;
use crate::json::result_text;
use crate::state::{TOOL_RESULT_DISPLAY, markers};

/// The messages, and the place of each tool result with the content that it comes from.
#[derive(Default)]
pub(super) struct Written<'a> {
    pub messages: Vec<JsonMap>,
    pub results: Vec<(usize, &'a Content)>,
}

/// Writes messages for a server. Private data of the screen is not in them.
#[must_use]
pub fn messages_to_json(messages: &[Message]) -> Vec<JsonMap> {
    write(messages).messages
}

/// The same for messages that are in the form of the protocol already: each gets an id, a known role and the usual
/// names of the fields.
#[must_use]
pub fn clean_messages(messages: Vec<JsonMap>) -> Vec<JsonMap> {
    let clean = |mut message| {
        model_form(&mut message);
        usual_names(message)
    };
    messages.into_iter().map(clean).collect()
}

/// Writes messages for the screen, with the full answers of MCP tools.
///
/// The newest answers stay within `max_bytes`. For an older one the text for the model stays. The usual limit is
/// [`MAX_HOST_HISTORY_BYTES`](super::MAX_HOST_HISTORY_BYTES).
///
/// # Errors
///
/// A medium has no data.
pub fn messages_to_host_history(messages: &[Message], max_bytes: usize) -> Result<Vec<JsonMap>> {
    let Written {
        mut messages,
        results,
    } = write(messages);
    let mut kept: usize = 0;
    let mut is_full = false;
    for (position, result) in results.into_iter().rev() {
        let Some(payload) = host_payload(result) else {
            continue;
        };
        let Some(message) = messages.get_mut(position) else {
            continue;
        };
        if !is_full {
            let shown = markers(result, TOOL_RESULT_DISPLAY).last();
            let text = message.get("content").map_or_else(String::new, result_text);
            let fields = host_fields(shown.unwrap_or(payload), model_items(result, &text));
            let total = kept.saturating_add(host_payload_size(&fields));
            if total <= max_bytes {
                kept = total;
                message.extend(fields);
                continue;
            }
            is_full = true;
        }
        message.insert(HOST_PAYLOAD_OMITTED.to_owned(), true.into());
    }
    screen_form(messages)
}

/// The same for messages that are in the form of the protocol, for example from a store.
///
/// # Errors
///
/// See [`messages_to_host_history`].
pub fn host_history(messages: Vec<JsonMap>, max_bytes: usize) -> Result<Vec<JsonMap>> {
    let repair = |message| {
        let mut message = usual_names(message);
        repair_model_items(&mut message);
        message
    };
    let messages = stored_form(messages.into_iter().map(repair).collect());
    screen_form(within_limit(messages, max_bytes))
}

fn usual_names(mut message: JsonMap) -> JsonMap {
    let role = protocol_role(message.get("role"));
    message.insert("role".to_owned(), role.into());
    message.entry("id").or_insert_with(|| new_id().into());
    if role == "tool" {
        if let Some(id) = message.remove("tool_call_id") {
            message.insert("toolCallId".to_owned(), id);
        }
        message.entry("toolCallId").or_insert_with(|| "".into());
    }
    message
}

fn write(messages: &[Message]) -> Written<'_> {
    let mut written = Written::default();
    let mut unanswered = HashSet::new();
    for message in messages {
        let role = role_of(&message.role);
        let has_result = |content: &Content| content.as_function_result().is_some();
        if message.contents.iter().any(has_result) {
            split(message, role, &mut unanswered, &mut written);
            continue;
        }
        let (content, calls) = write_segment(&message.contents, role);
        let id = message.message_id.clone().filter(|id| !id.is_empty());
        let mut json = JsonMap::from_iter([
            ("id".to_owned(), id.unwrap_or_else(new_id).into()),
            ("role".to_owned(), role.into()),
            ("content".to_owned(), content),
        ]);
        unanswered.clear();
        if !calls.is_empty() {
            let ids = calls.iter().filter_map(|call| call.get("id")?.as_str());
            unanswered.extend(ids.map(str::to_owned));
            json.insert("tool_calls".to_owned(), calls.into());
        }
        written.messages.push(json);
    }
    written
}

/// The content of a message, and its calls. Only a message of the person can have media; then its content is a list.
pub(super) fn write_segment<'a>(
    contents: impl IntoIterator<Item = &'a Content>,
    role: &str,
) -> (Value, Vec<Value>) {
    let mut text = String::new();
    let mut parts = Vec::new();
    let mut has_media = false;
    let mut calls = Vec::new();
    for content in contents {
        match &content.kind {
            ContentKind::Text(part) => {
                text.push_str(&part.text);
                if role == "user" {
                    parts.push(json!({"type": "text", "text": part.text}));
                }
            }
            ContentKind::Data(_) | ContentKind::Uri(_) if role == "user" => {
                if let Some(part) = write_medium(content) {
                    parts.push(part);
                    has_media = true;
                }
            }
            ContentKind::FunctionCall(call) => {
                let arguments = match &call.arguments {
                    None => Value::Null,
                    Some(Arguments::Text(text)) => text.as_str().into(),
                    Some(Arguments::Map(map)) => map.clone().into(),
                };
                calls.push(json!({
                    "id": call.call_id,
                    "type": "function",
                    "function": {"name": call.name, "arguments": arguments},
                }));
            }
            _ => {}
        }
    }
    let content = if has_media { parts.into() } else { text.into() };
    (content, calls)
}

/// The texts in these contents, joined. Reasoning is not a part of the answer.
#[must_use]
pub fn text_of_contents(contents: &[Content]) -> String {
    contents.iter().filter_map(Content::as_text).collect()
}
