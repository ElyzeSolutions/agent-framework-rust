//! Sandboxes without a virtual machine, and small helpers.

pub mod fake;
#[cfg(feature = "wasm")]
pub mod real;

use std::time::Duration;

use agent_framework_core::types::{Content, ContentKind, ErrorContent, JsonMap};
use agent_framework_core::{ContextProvider as _, Json, Tool, ToolContext, ToolError, Turn};
use agent_framework_hyperlight::{
    HyperlightCodeActProvider, HyperlightLimits, HyperlightOptions, Sandboxes,
};
use agent_framework_testkit::in_time;
use serde_json::json;

pub use fake::{Fake, raised, said};

/// The text of a run that took too long.
pub const TOO_LONG: &str = "Code execution exceeded its time limit.";

pub fn provider(sandboxes: &Sandboxes, options: HyperlightOptions) -> HyperlightCodeActProvider {
    HyperlightCodeActProvider::new(sandboxes.clone(), options).unwrap()
}

pub fn with_tools(tools: Vec<Tool>) -> HyperlightOptions {
    HyperlightOptions {
        tools,
        ..HyperlightOptions::default()
    }
}

/// These options, but with this time for a run.
pub fn with_time(milliseconds: u64, options: HyperlightOptions) -> HyperlightOptions {
    HyperlightOptions {
        limits: HyperlightLimits {
            execution_time: Duration::from_millis(milliseconds),
            ..options.limits
        },
        ..options
    }
}

/// Calls `execute_code` with this code.
pub async fn try_execute(
    tool: &Tool,
    code: &str,
    context: ToolContext,
) -> Result<Vec<Content>, ToolError> {
    let arguments = JsonMap::from_iter([("code".to_owned(), code.into())]);
    in_time(tool.invoke(arguments, context)).await
}

pub async fn execute(tool: &Tool, code: &str) -> Vec<Content> {
    let contents = try_execute(tool, code, ToolContext::default()).await;
    contents.unwrap()
}

/// What a provider adds to a run.
pub async fn turn_of(provider: &HyperlightCodeActProvider) -> Turn {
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

/// The details of the only error.
pub fn details(contents: &[Content]) -> Option<&str> {
    let errors = errors(contents);
    assert_eq!(errors.len(), 1, "{contents:?}");
    assert_eq!(errors[0].message.as_deref(), Some("Execution error"));
    errors[0].error_details.as_deref()
}

/// A tool with the whole numbers `a` and `b`.
pub fn numbers(name: &str, run: fn(i64, i64) -> i64) -> Tool {
    let schema = json!({
        "type": "object",
        "properties": {"a": {"type": "integer"}, "b": {"type": "integer"}},
        "required": ["a", "b"],
    });
    Tool::with_schema(name, "", schema, move |values: JsonMap, _| {
        let number = |name: &str| values[name].as_i64().unwrap();
        std::future::ready(Json(run(number("a"), number("b"))))
    })
}

pub fn compute() -> Tool {
    numbers("compute", |a, b| a + b)
}

/// Waits for something that happens in another thread.
pub async fn eventually(is_true: impl Fn() -> bool) {
    in_time(async {
        while !is_true() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
}
