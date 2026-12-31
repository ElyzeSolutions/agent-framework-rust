//! Interpreters without Python, and small helpers.

pub mod guest;
mod script;

use std::sync::Arc;

use agent_framework_core::types::{Content, ContentKind, ErrorContent, JsonMap};
use agent_framework_core::{Tool, ToolContext, ToolError, Turn};
use agent_framework_monty::{MontyCodeActProvider, MontyOptions, MontyRuntime};
use serde_json::{Value, json};

pub use guest::guest;
pub use script::{Play, Script};

pub fn provider(runtime: Arc<dyn MontyRuntime>, options: MontyOptions) -> MontyCodeActProvider {
    MontyCodeActProvider::new(runtime, options).unwrap()
}

/// A provider whose interpreter must not start.
pub fn idle(options: MontyOptions) -> MontyCodeActProvider {
    provider(Arc::new(Script::new([])), options)
}

pub fn with_tools(tools: Vec<Tool>) -> MontyOptions {
    MontyOptions {
        tools,
        ..MontyOptions::default()
    }
}

/// Calls `execute_code` with this code.
pub async fn try_execute(
    tool: &Tool,
    code: &str,
    context: ToolContext,
) -> Result<Vec<Content>, ToolError> {
    let arguments = JsonMap::from_iter([("code".to_owned(), code.into())]);
    tool.invoke(arguments, context).await
}

pub async fn execute(tool: &Tool, code: &str) -> Vec<Content> {
    let contents = try_execute(tool, code, ToolContext::default()).await;
    contents.unwrap()
}

/// What a provider adds to a run.
pub async fn turn_of(provider: &MontyCodeActProvider) -> Turn {
    use agent_framework_core::ContextProvider as _;

    let mut turn = Turn::default();
    provider.before_run(&mut turn).await.unwrap();
    turn
}

pub fn texts(contents: &[Content]) -> Vec<&str> {
    contents.iter().filter_map(Content::as_text).collect()
}

/// The errors in the contents.
pub fn errors(contents: &[Content]) -> Vec<&ErrorContent> {
    let errors = contents.iter().filter_map(|content| match &content.kind {
        ContentKind::Error(error) => Some(error),
        _ => None,
    });
    errors.collect()
}

/// The paths and the bytes of the captured files.
pub fn files(contents: &[Content]) -> Vec<(&str, Vec<u8>)> {
    use base64::Engine as _;

    let files = contents.iter().filter_map(|content| {
        let path = content.additional_properties.get("path")?.as_str()?;
        let data = content.base64_data().unwrap()?;
        let bytes = base64::engine::general_purpose::STANDARD.decode(data);
        Some((path, bytes.unwrap()))
    });
    files.collect()
}

/// A tool with two whole numbers.
pub fn numbers(name: &str, text: &str, describe: [&str; 2], run: fn(i64, i64) -> i64) -> Tool {
    let schema = json!({
        "type": "object",
        "properties": {
            "a": {"type": "integer", "description": describe[0]},
            "b": {"type": "integer", "description": describe[1]},
        },
        "required": ["a", "b"],
    });
    Tool::with_schema(name, text, schema, move |values: JsonMap, _| {
        let number = |name: &str| values[name].as_i64().unwrap();
        std::future::ready(agent_framework_core::Json(run(number("a"), number("b"))))
    })
}

pub fn add_tool() -> Tool {
    let texts = ["First addend", "Second addend"];
    numbers("add_tool", "Add two integers.", texts, |a, b| a + b)
}

pub fn mul_tool() -> Tool {
    let texts = ["First factor", "Second factor"];
    numbers("mul_tool", "Multiply two integers.", texts, |a, b| a * b)
}

pub fn no_arguments() -> Value {
    json!({"type": "object", "properties": {}})
}
