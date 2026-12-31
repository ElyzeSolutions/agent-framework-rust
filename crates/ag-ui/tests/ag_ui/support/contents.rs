//! Contents as JSON, built by the constructors of the framework.

use agent_framework_core::types::{Content, ToolOutput};
use serde_json::Value;

use super::values::AsValue;

/// A list of JSON objects with a `type` becomes a list of contents.
fn output(value: Value) -> ToolOutput {
    match value {
        Value::Array(items) if !items.is_empty() && items.iter().all(is_content) => {
            let read = |item| Content::list_from_json(item).expect("a content");
            items.into_iter().flat_map(read).collect::<Vec<_>>().into()
        }
        other => other.into(),
    }
}

fn is_content(value: &Value) -> bool {
    value.get("type").is_some()
}

pub fn function_result(call_id: impl Into<String>, result: impl AsValue) -> Value {
    Content::function_result(call_id, output(result.as_value()))
        .to_json()
        .into()
}

pub fn data(bytes: impl AsRef<[u8]>, media_type: &str) -> Value {
    Content::data(bytes, media_type).to_json().into()
}

pub fn uri(uri: &str, media_type: Option<&str>) -> Value {
    Content::uri(uri, media_type)
        .expect("an address")
        .to_json()
        .into()
}

pub fn content(value: &Value) -> Content {
    serde_json::from_value(value.clone()).expect("a content")
}

/// `state_update(text=.., state=..)`
pub fn state_update(text: &str, state: &Value) -> Value {
    let update = agent_framework_ag_ui::state_update(text).state(super::object(state));
    update.into_content().to_json().into()
}

/// `state_update(text=.., tool_result=..)`
pub fn shown_result(text: &str, shown: impl AsValue) -> Value {
    let update = agent_framework_ag_ui::state_update(text).show(shown.as_value());
    update.into_content().to_json().into()
}

pub fn mcp_result(call_id: &str, result: impl AsValue) -> Value {
    serde_json::json!({"type": "mcp_server_tool_result", "call_id": call_id, "output": result.as_value()})
}
