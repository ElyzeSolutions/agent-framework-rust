//! A conversation as text, for the model that writes a summary.

use agent_framework_core::types::{Arguments, Content, ContentKind, Message};
use serde_json::Value;

use crate::result_text::{NO_RESULT, items_text, output_text, value_text};

/// One line for one message: `1. [user] Hello`. It shows calls and results with their ids, and never reasoning or the text of an exception.
#[must_use]
pub fn message_line(number: usize, message: &Message) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut texts: Vec<&str> = Vec::new();
    for content in &message.contents {
        if let Some(part) = part(content) {
            if !texts.is_empty() {
                parts.push(std::mem::take(&mut texts).join(" "));
            }
            parts.push(part);
        } else {
            texts.extend(content.as_text().filter(|text| !text.is_empty()));
        }
    }
    if !texts.is_empty() {
        parts.push(texts.join(" "));
    }
    let mut line = parts.join("; ");
    if line.is_empty() {
        let types: Vec<_> = message.contents.iter().map(Content::type_name).collect();
        line = types.join(", ");
    }
    format!("{number}. [{}] {line}", message.role)
}

/// The lines of messages. The first one gets the number `first`.
pub(crate) fn message_lines<'a>(
    first: usize,
    messages: impl Iterator<Item = &'a Message>,
) -> String {
    let lines: Vec<_> = messages
        .enumerate()
        .map(|(place, message)| message_line(first + place, message))
        .collect();
    lines.join("\n")
}

fn part(content: &Content) -> Option<String> {
    Some(match &content.kind {
        ContentKind::FunctionCall(call) => {
            let arguments = arguments_text(call.arguments.as_ref());
            format!(
                "function_call {}({arguments}){}",
                call.name,
                call_id(&call.call_id)
            )
        }
        ContentKind::McpCall(call) => {
            let arguments = arguments_text(call.arguments.as_ref());
            format!(
                "mcp_tool_call {}({arguments}){}",
                call.tool_name,
                call_id(&call.call_id)
            )
        }
        ContentKind::ComputerCall(call) => {
            let actions = if call.actions.is_empty() {
                "no actions".to_owned()
            } else {
                value_text(&Value::Array(call.actions.clone()))
            };
            format!("computer_tool_call: {actions}{}", call_id(&call.call_id))
        }
        ContentKind::ComputerResult(result) => {
            let screenshot = if result.screenshot.is_some() {
                ": screenshot"
            } else {
                ""
            };
            format!(
                "computer_tool_result{screenshot}{}",
                call_id(&result.call_id)
            )
        }
        ContentKind::FunctionResult(result) => {
            let items = result
                .items
                .as_deref()
                .map(items_text)
                .filter(|text| !text.is_empty());
            let value = || result.result.as_ref().map(value_text);
            let text = items.or_else(value).unwrap_or_else(|| NO_RESULT.to_owned());
            let error = if result.exception.is_some() {
                "error: "
            } else {
                ""
            };
            format!("function_result: {error}{text}{}", call_id(&result.call_id))
        }
        ContentKind::McpResult(result) => {
            let text = result.output.as_ref().map(output_text);
            let text = text.unwrap_or_else(|| NO_RESULT.to_owned());
            let error = if content.to_json().contains_key("exception") {
                "error: "
            } else {
                ""
            };
            format!("mcp_tool_result: {error}{text}{}", call_id(&result.call_id))
        }
        ContentKind::ApprovalRequest(request) => {
            let name = called_name(Some(&request.function_call));
            format!("approval_request: {name} [id={}]", request.id)
        }
        ContentKind::ApprovalResponse(response) => {
            let name = called_name(response.function_call.as_deref());
            let approved = if response.approved { "True" } else { "False" };
            format!(
                "approval_response: {name} [id={}] approved={approved}",
                response.id
            )
        }
        _ => return None,
    })
}

fn call_id(id: &str) -> String {
    if id.is_empty() {
        String::new()
    } else {
        format!(" [call_id={id}]")
    }
}

fn arguments_text(arguments: Option<&Arguments>) -> String {
    match arguments {
        None => String::new(),
        Some(Arguments::Text(text)) => text.clone(),
        Some(Arguments::Map(map)) => value_text(&Value::Object(map.clone())),
    }
}

fn called_name(call: Option<&Content>) -> &str {
    match call.map(|call| &call.kind) {
        Some(ContentKind::FunctionCall(call)) => &call.name,
        Some(ContentKind::McpCall(call)) => &call.tool_name,
        Some(ContentKind::SearchCall(call)) => &call.tool_name,
        _ => "",
    }
}
