//! What the tests of all targets use: a server in memory, a recorder of spans and logs, a client for a model.

pub mod fake;
pub mod gate;
pub mod http;
pub mod model;
pub mod process;
pub mod record;

use agent_framework_core::types::{Content, JsonMap};
use agent_framework_core::{Session, Tool, ToolContext, ToolError, ToolRunner, Values};
use serde_json::Value;

/// A JSON object from a JSON value.
pub fn object(value: Value) -> JsonMap {
    match value {
        Value::Object(object) => object,
        other => panic!("not an object: {other}"),
    }
}

/// The tool with this name.
pub fn find<'a>(tools: &'a [Tool], name: &str) -> &'a Tool {
    let found = tools.iter().find(|tool| tool.name() == name);
    found.unwrap_or_else(|| panic!("no tool {name} in {:?}", names(tools)))
}

pub fn names(tools: &[Tool]) -> Vec<&str> {
    tools.iter().map(Tool::name).collect()
}

/// Runs a tool as the loop does.
pub async fn run_with(
    tool: &Tool,
    arguments: Value,
    context: ToolContext,
) -> Result<Vec<Content>, ToolError> {
    match tool.runner() {
        ToolRunner::Local(body) => body.call(object(arguments), context).await,
        _ => panic!("the tool does not run here"),
    }
}

pub async fn run(tool: &Tool, arguments: Value) -> Result<Vec<Content>, ToolError> {
    run_with(tool, arguments, ToolContext::default()).await
}

/// The context of a call in a run with a session.
pub fn context(values: Values, session: &Session) -> ToolContext {
    ToolContext {
        session: Some(session.clone()),
        values,
        ..ToolContext::default()
    }
}

/// All texts, one line each.
pub fn text(contents: &[Content]) -> String {
    let texts: Vec<_> = contents
        .iter()
        .filter_map(|content| Some(content.as_text_content()?.text.as_str()))
        .collect();
    texts.join("\n")
}
