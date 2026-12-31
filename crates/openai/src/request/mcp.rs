//! Tools of an MCP server that the service calls: the calls, their outputs, and the questions to a person.

use agent_framework_core::types::{
    ApprovalRequest, ApprovalResponse, Arguments, Content, ContentKind, McpCall, McpResult,
    ToolOutput,
};
use serde_json::Value;

use super::calls::json_text;
use super::item::{Item, not_empty, raw_item, text};

const REQUEST: &str = "approval_request_id";

/// The item for a call. Its output comes later into the same item.
pub(super) fn call(content: &Content, call: &McpCall) -> Option<Value> {
    if call.call_id.is_empty() {
        return None;
    }
    let own = content.additional_properties.get(REQUEST);
    let request = match own {
        Some(Value::String(id)) => Some(id.as_str()),
        _ => raw_item(content).and_then(|raw| text(raw, REQUEST)),
    };
    let item = Item::new("mcp_call")
        .with("id", call.call_id.as_str())
        .with(
            "server_label",
            call.server_name.as_deref().unwrap_or_default(),
        )
        .with("name", call.tool_name.as_str())
        .with(
            "arguments",
            arguments(call.arguments.as_ref()).unwrap_or_default(),
        )
        .maybe(REQUEST, not_empty(request));
    Some(item.into())
}

fn arguments(arguments: Option<&Arguments>) -> Option<String> {
    Some(match arguments? {
        Arguments::Text(text) => text.clone(),
        Arguments::Map(map) => json_text(&Value::Object(map.clone())),
    })
}

/// The output of a call as one text.
pub(super) fn output(result: &McpResult) -> String {
    match &result.output {
        Some(ToolOutput::Json(Value::Array(entries))) => entries.iter().map(entry).collect(),
        Some(ToolOutput::List(entries)) => entries
            .iter()
            .map(|output| match output {
                ToolOutput::Content(content) => content_text(content),
                ToolOutput::Json(value) => entry(value),
                list @ ToolOutput::List(_) => json(list),
            })
            .collect(),
        None | Some(ToolOutput::Json(Value::Null)) => String::new(),
        Some(ToolOutput::Json(Value::String(text))) => text.clone(),
        Some(ToolOutput::Json(other)) => json_text(other),
        Some(ToolOutput::Content(content)) => content_text(content),
    }
}

fn entry(value: &Value) -> String {
    let text = value.as_str().or_else(|| value.get("text")?.as_str());
    text.map_or_else(|| json_text(value), str::to_owned)
}

fn content_text(content: &Content) -> String {
    let text = content
        .as_text()
        .or_else(|| content.as_reasoning()?.text.as_deref());
    text.map_or_else(|| json(content), str::to_owned)
}

fn json(value: impl serde::Serialize) -> String {
    json_text(&serde_json::to_value(value).unwrap_or_default())
}

/// A question about a tool of the service. A question about a tool of this program never goes to the service.
pub(super) fn request(request: &ApprovalRequest) -> Option<Value> {
    let (name, server, arguments) = hosted_call(&request.function_call)?;
    let item = Item::new("mcp_approval_request")
        .with("id", request.id.as_str())
        .with(
            "arguments",
            self::arguments(arguments).unwrap_or_else(|| "{}".to_owned()),
        )
        .with("name", name)
        .with("server_label", server.unwrap_or_default());
    Some(item.into())
}

/// The answer of a person to such a question.
pub(super) fn response(response: &ApprovalResponse) -> Option<Value> {
    hosted_call(response.function_call.as_deref()?)?;
    let item = Item::new("mcp_approval_response")
        .with("approval_request_id", response.id.as_str())
        .with("approve", response.approved);
    Some(item.into())
}

type HostedCall<'a> = (&'a str, Option<&'a str>, Option<&'a Arguments>);

fn hosted_call(call: &Content) -> Option<HostedCall<'_>> {
    match &call.kind {
        ContentKind::FunctionCall(call) if call.hosted => Some((
            &call.name,
            call.server_name.as_deref(),
            call.arguments.as_ref(),
        )),
        ContentKind::McpCall(call) => Some((
            &call.tool_name,
            call.server_name.as_deref(),
            call.arguments.as_ref(),
        )),
        _ => None,
    }
}
