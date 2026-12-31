//! What the tools of the service gave back.

use agent_framework_core::types::{
    Annotation, Content, FunctionResult, JsonMap, McpResult, ShellOutput, ToolOutput,
};
use serde_json::Value;

use super::blocks::{noted, text_block};
use super::citations::region;
use super::json::{Fields, own_property};
use crate::request::EDITOR_RESULT;
use crate::{MCP_IS_ERROR, SERVER_TOOL_BLOCK};

/// What a later request must have again: the type of the block, who called the tool, and for a result what it gave.
pub(super) fn server_block(block: &Value, with_content: bool) -> JsonMap {
    let mut own = JsonMap::from_iter([("type".to_owned(), block.kind().into())]);
    let keys = ["caller", "content"];
    for key in keys.into_iter().take(1 + usize::from(with_content)) {
        if let Some(value) = block.field(key) {
            own.insert(key.to_owned(), value.clone());
        }
    }
    own_property(SERVER_TOOL_BLOCK, own)
}

fn call_id(block: &Value) -> &str {
    block.text("tool_use_id").unwrap_or_default()
}

pub(super) fn mcp(block: &Value) -> Content {
    let output = match block.field("content") {
        None => None,
        Some(Value::String(text)) if text.is_empty() => None,
        Some(Value::String(text)) => Some(vec![Content::text(text.as_str())]),
        Some(Value::Array(parts)) if parts.is_empty() => None,
        Some(Value::Array(parts)) => Some(parts.iter().map(mcp_part).collect()),
        Some(part) => Some(vec![mcp_part(part)]),
    };
    let mut content = Content::from(McpResult {
        call_id: call_id(block).to_owned(),
        output: output.map(ToolOutput::from),
    });
    if let Some(failed) = block.field("is_error").and_then(Value::as_bool) {
        content.additional_properties = own_property(MCP_IS_ERROR, failed);
    }
    content
}

fn mcp_part(part: &Value) -> Content {
    match part.kind() {
        "text" => text_block(part),
        _ => super::blocks::unknown(part.clone()),
    }
}

/// The result of a search or of a page. The program sees it, and the service gets it back as it came.
pub(super) fn web(block: &Value) -> Content {
    let result = block.field("content").cloned().unwrap_or_default();
    let mut content = Content::function_result(call_id(block), ToolOutput::Json(result));
    content.additional_properties = server_block(block, true);
    content
}

pub(super) fn code(block: &Value) -> Content {
    let mut outputs = Vec::new();
    if let Some(result) = block.field("content") {
        if let Some(code) = error_code(result) {
            outputs.push(Content::error(code));
        } else {
            let texts = ["stdout", "encrypted_stdout"].into_iter();
            outputs.extend(
                texts
                    .filter_map(|key| result.filled(key))
                    .map(Content::text),
            );
            outputs.extend(result.filled("stderr").map(Content::error));
            outputs.extend(files(result));
        }
    }
    Content::code_interpreter_result(call_id(block), outputs)
}

pub(super) fn bash(block: &Value) -> Content {
    let mut outputs = Vec::new();
    if let Some(result) = block.field("content") {
        if let Some(code) = error_code(result) {
            outputs.push(Content::from(ShellOutput {
                stderr: Some(code.to_owned()),
                timed_out: Some(code == "execution_time_exceeded"),
                ..ShellOutput::default()
            }));
        } else {
            outputs.push(Content::from(ShellOutput {
                stdout: result.name("stdout"),
                stderr: result.name("stderr"),
                exit_code: result.number("return_code"),
                timed_out: Some(false),
            }));
            outputs.extend(files(result));
        }
    }
    Content::shell_result(call_id(block), outputs)
}

fn error_code(result: &Value) -> Option<&str> {
    let is_error = result.kind().ends_with("_error");
    let code = result.text("error_code");
    code.or_else(|| is_error.then_some("unavailable"))
}

fn files(result: &Value) -> impl Iterator<Item = Content> {
    let files = result.list("content").iter();
    files.filter_map(|file| file.filled("file_id").map(Content::hosted_file))
}

pub(super) fn editor(block: &Value) -> Content {
    let result = block.field("content").unwrap_or(&Value::Null);
    let text =
        |text: &str, notes: Vec<Annotation>| noted(text, (!notes.is_empty()).then_some(notes));
    let lines = || {
        let lines: Vec<_> = result
            .list("lines")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        lines.join("\n")
    };
    let span = |start: &str, count: &str| {
        let (start, count) = (result.number(start)?, result.number(count)?);
        Some(region(
            Annotation::citation(),
            start,
            start.saturating_add(count),
        ))
    };
    let output = match result.kind().strip_prefix("text_editor_code_execution_") {
        Some("tool_result_error") => {
            let message = result.filled("error_message").or(result.text("error_code"));
            Some(Content::error(message.unwrap_or_default()))
        }
        Some("view_result") => Some(text(
            result.text("content").unwrap_or_default(),
            span("start_line", "num_lines").into_iter().collect(),
        )),
        Some("str_replace_result") => {
            let lines = lines();
            let old = span("old_start", "old_lines");
            let new = span("new_start", "new_lines").map(|note| {
                if lines.is_empty() {
                    note
                } else {
                    note.with("snippet", lines.as_str())
                }
            });
            Some(text(&lines, old.into_iter().chain(new).collect()))
        }
        Some("create_result") => {
            let is_update = result.field("is_file_update").and_then(Value::as_bool);
            let is_update = if is_update == Some(true) {
                "True"
            } else {
                "False"
            };
            Some(Content::text(format!("File update: {is_update}")))
        }
        _ => None,
    };
    let mut content = Content::from(FunctionResult::new(
        call_id(block),
        output.into_iter().collect(),
    ));
    // The result cannot go back to the service, so a later request must know what it is.
    let kind = JsonMap::from_iter([("type".to_owned(), EDITOR_RESULT.into())]);
    content.additional_properties = own_property(SERVER_TOOL_BLOCK, kind);
    content
}
