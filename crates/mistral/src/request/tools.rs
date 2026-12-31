//! The tools and the choice between them.

use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{ChatOptions, Tool, ToolChoice, ToolMode, ToolRunner};
use serde_json::{Value, json};

pub(super) fn add(options: &ChatOptions, fields: &mut JsonMap) -> Result<()> {
    if let Some(choice) = &options.tool_choice {
        fields.insert("tool_choice".to_owned(), written(choice));
    }
    // Mistral cannot choose between some of the tools. So it gets only the allowed ones.
    let allowed = options.allowed_tools();
    let tools = options.tools.iter().filter(|tool| allowed.has(tool));
    let tools: Vec<_> = tools.map(tool).collect();
    allowed.check(tools.is_empty())?;
    if !tools.is_empty() {
        fields.insert("tools".to_owned(), tools.into());
    }
    Ok(())
}

fn written(choice: &ToolChoice) -> Value {
    match (choice.mode(), choice.function_name()) {
        (ToolMode::Auto, _) => "auto".into(),
        (ToolMode::None, _) => "none".into(),
        (ToolMode::Required, None) => "required".into(),
        (ToolMode::Required, Some(name)) => {
            json!({"type": "function", "function": {"name": name}})
        }
    }
}

fn tool(tool: &Tool) -> Value {
    if let ToolRunner::Service(own) = tool.runner() {
        return Value::Object(JsonMap::clone(own));
    }
    let spec = tool.spec();
    json!({
        "type": "function",
        "function": {
            "name": spec.name,
            "description": spec.description,
            "parameters": *spec.parameters,
        },
    })
}
