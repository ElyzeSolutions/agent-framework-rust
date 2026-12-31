//! Contents as JSON, built by the constructors of the framework.

use agent_framework_core::types::{Content, ToolOutput};
use serde_json::Value;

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

pub fn function_result(call_id: impl Into<String>, result: Value) -> Value {
    Content::function_result(call_id, output(result))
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
