//! Calls of tools.

use agent_framework_core::types::{Content, JsonMap};
use agent_framework_core::{Tool, ToolContext, ToolError};
use serde_json::Value;

pub(crate) fn map(value: Value) -> JsonMap {
    let Value::Object(map) = value else {
        panic!("not an object: {value}")
    };
    map
}

/// The contents that the tool gives.
pub(crate) async fn invoke(tool: &Tool, arguments: Value) -> Result<Vec<Content>, ToolError> {
    tool.invoke(map(arguments), ToolContext::default()).await
}

/// The text that the tool gives.
pub(crate) async fn call(tool: &Tool, arguments: Value) -> String {
    let contents = invoke(tool, arguments).await.unwrap();
    contents.iter().filter_map(Content::as_text).collect()
}

/// The place, the rule and the whole text of the error about the arguments.
pub(crate) async fn refusal(tool: &Tool, arguments: Value) -> (String, String, String) {
    match invoke(tool, arguments).await {
        Err(ToolError::InvalidArguments(error)) => (error.path, error.rule, error.detail),
        other => panic!("{other:?}"),
    }
}
