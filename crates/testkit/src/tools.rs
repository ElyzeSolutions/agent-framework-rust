//! Tools for tests.

use agent_framework_core::types::JsonMap;
use agent_framework_core::{Tool, ToolError};
use serde_json::{Value, json};

/// A tool with text arguments that are all required. It answers with the text that `run` makes. See [`Tool::call_count`].
pub fn tool(
    name: &str,
    arguments: &[&str],
    run: impl Fn(&JsonMap) -> String + Send + Sync + 'static,
) -> Tool {
    Tool::with_schema(name, "", schema(arguments), move |values: JsonMap, _| {
        std::future::ready(run(&values))
    })
}

/// A tool without arguments that always fails with this text.
#[must_use]
pub fn failing_tool(name: &str, text: &str) -> Tool {
    let text = text.to_owned();
    Tool::with_schema(name, "", schema(&[]), move |_: JsonMap, _| {
        std::future::ready(Err::<String, _>(ToolError::message(text.clone())))
    })
}

fn schema(arguments: &[&str]) -> Value {
    let properties = arguments
        .iter()
        .map(|name| ((*name).to_owned(), json!({"type": "string"})));
    let properties: JsonMap = properties.collect();
    json!({"type": "object", "properties": properties, "required": arguments})
}
