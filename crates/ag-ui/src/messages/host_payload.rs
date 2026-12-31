//! Results of MCP tools: one text for the screen, and the parts for the model.
//!
//! The screen can get private data for a widget. That data never goes to the model.

use agent_framework_core::types::{
    Content, ContentKind, FunctionResult, JsonMap, McpResult, Result, ToolOutput,
};
use serde_json::{Value, json};

use super::media::shown_medium;
use crate::json::{is_deeper_than, read_object, result_text, size};
use crate::state::markers;

/// The property of a tool result with the whole answer of the MCP server.
pub const MCP_HOST_PAYLOAD: &str = "_mcp_tool_result_host_payload";
/// Marks a message of the protocol as the result of an MCP tool.
pub const MCP_RESULT: &str = "_agentFrameworkMcpResult";
/// The parts for the model.
pub const MODEL_CONTENT: &str = "_agentFrameworkModelContent";
/// The answer for the screen, in stored messages.
pub const HOST_PAYLOAD: &str = "_agentFrameworkHostPayload";
/// The answer for the screen was too long and is gone.
pub const HOST_PAYLOAD_OMITTED: &str = "_agentFrameworkHostPayloadOmitted";

/// The most bytes that all answers for the screen can have in one conversation.
pub const MAX_HOST_HISTORY_BYTES: usize = 8 * 1024 * 1024;

const PRIVATE: [&str; 6] = [
    "_meta",
    MCP_HOST_PAYLOAD,
    MCP_RESULT,
    HOST_PAYLOAD,
    MODEL_CONTENT,
    HOST_PAYLOAD_OMITTED,
];
const UNAVAILABLE: &str = "Tool result unavailable.";
const FAILED: &str = "Error: Function failed.";
/// No real part is nested deeper.
const MAX_DEPTH: usize = 64;

/// Is this message the result of an MCP tool?
pub(crate) fn is_mcp_result(message: &JsonMap) -> bool {
    message.get(MCP_RESULT) == Some(&Value::Bool(true))
}

/// The answer of the MCP server in a tool result. The result itself wins over its parts, a later part over an earlier one.
pub(crate) fn host_payload(result: &Content) -> Option<&Value> {
    let outer = result.additional_properties.get(MCP_HOST_PAYLOAD);
    outer.or_else(|| markers(result, MCP_HOST_PAYLOAD).last())
}

/// The three private fields of a message with an MCP result.
pub(crate) fn host_fields(payload: &Value, model_items: Vec<Value>) -> JsonMap {
    JsonMap::from_iter([
        (MCP_RESULT.to_owned(), true.into()),
        (HOST_PAYLOAD.to_owned(), result_text(payload).into()),
        (MODEL_CONTENT.to_owned(), model_items.into()),
    ])
}

/// The parts of a tool result for the model, without private data.
pub(crate) fn model_items(result: &Content, text: &str) -> Vec<Value> {
    let clean = |item: &Content| {
        let mut item = item.to_json();
        remove_private(&mut item);
        Value::Object(item)
    };
    let items = match &result.kind {
        ContentKind::FunctionResult(FunctionResult {
            items: Some(items), ..
        }) => Some(items.iter().map(clean).collect()),
        ContentKind::McpResult(McpResult {
            output: Some(ToolOutput::List(outputs)),
            ..
        }) => outputs
            .iter()
            .map(|output| match output {
                ToolOutput::Content(item) => Some(clean(item)),
                _ => None,
            })
            .collect(),
        _ => None,
    };
    items.unwrap_or_else(|| vec![json!({"type": "text", "text": text})])
}

fn remove_private(item: &mut JsonMap) {
    let Some(Value::Object(properties)) = item.get_mut("additional_properties") else {
        return;
    };
    properties.retain(|name, _| !PRIVATE.contains(&name.as_str()));
    if properties.is_empty() {
        item.remove("additional_properties");
    }
}

/// Reads the parts for the model back. A list with any mistake gives nothing.
pub(super) fn read_model_items(items: Option<&Value>) -> Option<Vec<Content>> {
    let list = items?.as_array()?;
    if is_deeper_than(items?, MAX_DEPTH) {
        return None;
    }
    list.iter()
        .map(|item| {
            let mut item = item.as_object()?.clone();
            let is_text = item.get("type")? == "text";
            if is_text && item.get("text").is_some_and(|text| !text.is_string()) {
                return None;
            }
            remove_private(&mut item);
            let content = Content::from_json(item).ok()?;
            (!matches!(content.kind, ContentKind::Other(_))).then_some(content)
        })
        .collect()
}

/// The plain texts in an answer for the screen, when the parts for the model are broken.
pub(super) fn safe_text(payload: Option<&JsonMap>) -> String {
    let Some(payload) = payload else {
        return UNAVAILABLE.to_owned();
    };
    if payload.get("isError") == Some(&Value::Bool(true)) {
        return FAILED.to_owned();
    }
    let Some(Value::Array(items)) = payload.get("content") else {
        return UNAVAILABLE.to_owned();
    };
    let texts: Vec<&str> = items
        .iter()
        .filter_map(|item| match item.get("type")?.as_str()? {
            "text" => item.get("text")?.as_str(),
            "resource" => item.get("resource")?.get("text")?.as_str(),
            _ => None,
        })
        .collect();
    if texts.is_empty() {
        "null".to_owned()
    } else {
        texts.join("\n")
    }
}

/// The text for the model when the answer for the screen is gone.
fn model_text(message: &JsonMap) -> String {
    let Some(Value::Array(items)) = message.get(MODEL_CONTENT) else {
        return UNAVAILABLE.to_owned();
    };
    if items.is_empty() {
        return String::new();
    }
    let texts: Vec<&str> = items
        .iter()
        .filter(|item| item.get("type").is_some_and(|name| name == "text"))
        .filter_map(|item| item.get("text")?.as_str())
        .collect();
    let text = texts.join("\n");
    if text.is_empty() {
        UNAVAILABLE.to_owned()
    } else {
        text
    }
}

fn screen_value(message: &JsonMap) -> &Value {
    message
        .get(HOST_PAYLOAD)
        .or_else(|| message.get("content"))
        .unwrap_or(&Value::Null)
}

/// The bytes that the answer for the screen and the parts for the model need in this message.
#[must_use]
pub fn host_payload_size(message: &JsonMap) -> usize {
    let items = message
        .get(MODEL_CONTENT)
        .filter(|items| items.is_array())
        .map_or(0, size);
    size(screen_value(message)).saturating_add(items)
}

/// The form for the store: `content` has the text for the model, so a reader that ignores the private fields is safe.
pub(crate) fn stored_form(messages: Vec<JsonMap>) -> Vec<JsonMap> {
    let store = |mut message: JsonMap| {
        if is_mcp_result(&message) {
            let payload = result_text(screen_value(&message));
            message.insert("content".to_owned(), model_text(&message).into());
            message.insert(HOST_PAYLOAD.to_owned(), payload.into());
        }
        message
    };
    messages.into_iter().map(store).collect()
}

/// The form for the screen: `content` has the answer of the MCP server, and media have the form of the protocol.
///
/// # Errors
///
/// A stored medium has no data, or a media type that is not a text.
pub fn screen_form(messages: Vec<JsonMap>) -> Result<Vec<JsonMap>> {
    messages
        .into_iter()
        .map(|mut message| {
            if is_mcp_result(&message)
                && let Some(payload) = message.remove(HOST_PAYLOAD)
                && !payload.is_null()
            {
                message.insert("content".to_owned(), result_text(&payload).into());
            }
            if message.get("role").is_some_and(|role| role == "user")
                && let Some(Value::Array(parts)) = message.get_mut("content")
            {
                for part in parts {
                    *part = shown_medium(part)?;
                }
            }
            Ok(message)
        })
        .collect()
}

/// Keeps the newest answers for the screen within `max_bytes`. An older one keeps only the text for the model.
pub(crate) fn within_limit(mut messages: Vec<JsonMap>, max_bytes: usize) -> Vec<JsonMap> {
    let mut kept: usize = 0;
    for message in messages.iter_mut().rev() {
        if !is_mcp_result(message) {
            continue;
        }
        let total = kept.saturating_add(host_payload_size(message));
        if total <= max_bytes {
            kept = total;
            continue;
        }
        let text = model_text(message);
        for name in [MCP_RESULT, MODEL_CONTENT, HOST_PAYLOAD] {
            message.remove(name);
        }
        message.insert("content".to_owned(), text.into());
        message.insert(HOST_PAYLOAD_OMITTED.to_owned(), true.into());
    }
    messages
}

/// Leaves only what a model can see: no private field, and the text for the model as `content`.
pub(super) fn model_form(message: &mut JsonMap) {
    if !is_mcp_result(message) {
        return;
    }
    let text = model_text(message);
    for name in [
        MCP_RESULT,
        HOST_PAYLOAD,
        MODEL_CONTENT,
        HOST_PAYLOAD_OMITTED,
    ] {
        message.remove(name);
    }
    message.insert("content".to_owned(), text.into());
}

/// Replaces broken parts for the model by a safe text.
pub(super) fn repair_model_items(message: &mut JsonMap) {
    if !is_mcp_result(message) || read_model_items(message.get(MODEL_CONTENT)).is_some() {
        return;
    }
    let content = message.get("content");
    let text = if message.contains_key(HOST_PAYLOAD) {
        content.map_or_else(|| UNAVAILABLE.to_owned(), result_text)
    } else {
        let failed = content
            .and_then(read_object)
            .is_some_and(|payload| payload.get("isError") == Some(&Value::Bool(true)));
        if failed { FAILED } else { UNAVAILABLE }.to_owned()
    };
    message.insert(
        MODEL_CONTENT.to_owned(),
        json!([{"type": "text", "text": text}]),
    );
}
