//! Calls of tools and their results: tools of this program, tools of the service, and tools of MCP servers.

use agent_framework_core::types::{
    Arguments, Content, ContentKind, Error, ErrorKind, FunctionCall, FunctionResult, JsonMap,
    Letters, McpCall, McpResult, Result, ToolOutput, get_property, spaced_json,
};
use serde_json::Value;

use super::contents::image;
use super::item::{Item, not_empty};
use crate::{MCP_IS_ERROR, NAMESPACE, SERVER_TOOL_BLOCK};

/// How the ids of server tools start. Older conversations have nothing else that names such a call.
const SERVER_ID: &str = "srvtoolu_";

/// The results of server tools that go back as they came.
const SERVER_RESULTS: [&str; 2] = ["web_fetch_tool_result", "web_search_tool_result"];

/// The result of the editor in the code sandbox. Its call is not sent again, so the result cannot be either.
pub(crate) const EDITOR_RESULT: &str = "text_editor_code_execution_tool_result";

/// Writes a call. A server tool ran at the service, and the service must see that it was its own tool.
pub(super) fn call(content: &Content, call: &FunctionCall) -> Result<Item> {
    let block = server_block(content)?;
    let is_server = match block {
        Some(block) => match block.get("type").and_then(Value::as_str) {
            Some("server_tool_use") => true,
            other => return Err(unknown("call", other)),
        },
        None => call.call_id.starts_with(SERVER_ID),
    };
    let kind = if is_server {
        "server_tool_use"
    } else {
        "tool_use"
    };
    let item = Item::new(kind)
        .with("id", call.call_id.as_str())
        .with("name", call.name.as_str())
        .with("input", call.arguments_map());
    with_caller(item, block)
}

/// Writes a result. `None`: the service cannot take this one again.
pub(super) fn result(content: &Content, result: &FunctionResult) -> Result<Option<Item>> {
    let call_id = result.call_id.as_str();
    let Some(block) = server_block(content)? else {
        if call_id.starts_with(SERVER_ID) {
            return Err(wrong(format!(
                "Anthropic server-tool result '{call_id}' cannot be replayed because its provider metadata is missing."
            )));
        }
        let item = Item::new("tool_result")
            .with("tool_use_id", call_id)
            .with("content", output(result)?)
            .with("is_error", result.exception.is_some());
        return Ok(Some(item));
    };
    match block.get("type").and_then(Value::as_str) {
        Some(EDITOR_RESULT) => Ok(None),
        Some(kind) if SERVER_RESULTS.contains(&kind) => {
            let own = block.get("content").ok_or_else(|| {
                wrong("Anthropic server-tool result metadata is missing content.")
            })?;
            let item = Item::new(kind)
                .with("tool_use_id", call_id)
                .with("content", own.clone());
            with_caller(item, Some(block)).map(Some)
        }
        other => Err(unknown("result", other)),
    }
}

/// True when the service gets the same content back that it sent.
pub(super) fn is_replayable(content: &Content) -> bool {
    let block = server_block(content).ok().flatten();
    match &content.kind {
        ContentKind::FunctionCall(body) => {
            let is_server = block.is_some() || body.call_id.starts_with(SERVER_ID);
            is_server && call(content, body).is_ok()
        }
        ContentKind::FunctionResult(body) => {
            block.is_some() && matches!(result(content, body), Ok(Some(_)))
        }
        _ => false,
    }
}

fn server_block(content: &Content) -> Result<Option<&JsonMap>> {
    let properties = &content.additional_properties;
    match get_property(properties, NAMESPACE, SERVER_TOOL_BLOCK) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(block)) => Ok(Some(block)),
        Some(_) => Err(wrong(
            "Anthropic server-tool replay metadata must be a mapping.",
        )),
    }
}

/// Another tool can call a tool of the service, for example code in its sandbox.
fn with_caller(item: Item, block: Option<&JsonMap>) -> Result<Item> {
    match block.and_then(|block| block.get("caller")) {
        None | Some(Value::Null) => Ok(item),
        Some(caller @ Value::Object(_)) => Ok(item.with("caller", caller.clone())),
        Some(_) => Err(wrong(
            "Anthropic server-tool caller metadata must be a mapping.",
        )),
    }
}

/// The parts of a result that the service can read, or else its text.
fn output(result: &FunctionResult) -> Result<Value> {
    let mut parts = Vec::new();
    for item in result.items.iter().flatten() {
        let part = match &item.kind {
            ContentKind::Text(body) if body.text.is_empty() => continue,
            ContentKind::Text(body) => Some(text(&body.text)),
            _ => image(item)?.map(Value::from),
        };
        if part.is_none() {
            let (content, media_type) = (item.type_name(), item.media_type());
            // Safe in a log: `content` is the name of a type.
            tracing::debug!(
                content,
                media_type,
                "the service cannot read this part of a tool result"
            );
        }
        parts.extend(part);
    }
    if !parts.is_empty() {
        return Ok(parts.into());
    }
    Ok(match &result.result {
        None | Some(Value::Null) => "".into(),
        Some(Value::String(text)) => text.as_str().into(),
        Some(other) => json_text(other).into(),
    })
}

pub(super) fn mcp_call(call: &McpCall) -> Item {
    let arguments = call.arguments.as_ref();
    Item::new("mcp_tool_use")
        .with("id", call.call_id.as_str())
        .with("name", call.tool_name.as_str())
        .with("server_name", call.server_name.as_deref().unwrap_or(""))
        .with("input", arguments.map_or_default(Arguments::to_map))
}

pub(super) fn mcp_result(content: &Content, result: &McpResult) -> Result<Item> {
    let properties = &content.additional_properties;
    let failed = get_property(properties, NAMESPACE, MCP_IS_ERROR).and_then(Value::as_bool);
    Ok(Item::new("mcp_tool_result")
        .with("tool_use_id", result.call_id.as_str())
        .with("content", mcp_output(result.output.as_ref())?)
        .maybe("is_error", failed))
}

/// The service takes a text or a list of texts.
fn mcp_output(output: Option<&ToolOutput>) -> Result<Value> {
    let unsupported = |what: &str| {
        let text = format!("Unsupported MCP tool result output type for Anthropic replay: {what}");
        Err(wrong(text))
    };
    Ok(match output {
        None | Some(ToolOutput::Json(Value::Null)) => "".into(),
        Some(ToolOutput::Json(Value::String(text))) => text.as_str().into(),
        Some(ToolOutput::Json(value @ Value::Object(_))) => match json_text_block(value) {
            Some(block) => vec![block].into(),
            None => json_text(value).into(),
        },
        Some(ToolOutput::Json(Value::Array(items))) => {
            text_list(items.iter().map(json_text_block).collect())
        }
        Some(ToolOutput::List(items)) => {
            let block = |item: &ToolOutput| match item {
                ToolOutput::Content(content) => content.as_text().map(text),
                ToolOutput::Json(value) => json_text_block(value),
                ToolOutput::List(_) => None,
            };
            text_list(items.iter().map(block).collect())
        }
        Some(ToolOutput::Content(content)) => return unsupported(content.type_name()),
        Some(ToolOutput::Json(Value::Bool(_))) => return unsupported("boolean"),
        Some(ToolOutput::Json(Value::Number(_))) => return unsupported("number"),
    })
}

fn text_list(blocks: Vec<Option<Value>>) -> Value {
    let all = blocks.len();
    let blocks: Vec<_> = blocks.into_iter().flatten().collect();
    if blocks.len() < all {
        let left_out = all - blocks.len();
        // Safe in a log: `left_out` is a number.
        tracing::debug!(left_out, "the service takes only texts of an MCP result");
    }
    if blocks.is_empty() {
        "".into()
    } else {
        blocks.into()
    }
}

fn json_text_block(value: &Value) -> Option<Value> {
    let is_text = value.get("type").and_then(Value::as_str) == Some("text");
    let own = value.get("text").and_then(Value::as_str);
    own.filter(|_| is_text).map(text)
}

fn text(text: &str) -> Value {
    Item::new("text").with("text", text).into()
}

fn json_text(value: &Value) -> String {
    spaced_json(value, Letters::Ascii, false)
}

fn unknown(what: &str, kind: Option<&str>) -> Error {
    let kind = not_empty(kind).unwrap_or("none");
    wrong(format!(
        "Unsupported Anthropic server-tool {what} metadata type: '{kind}'."
    ))
}

fn wrong(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::Content, text)
}
