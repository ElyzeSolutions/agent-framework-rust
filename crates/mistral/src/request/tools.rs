//! The tools and the choice between them.

use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{ChatOptions, Tool, ToolChoice, ToolMode, ToolRunner};
use serde_json::{Value, json};

pub(super) fn add(options: &ChatOptions, fields: &mut JsonMap) -> Result<()> {
    let choice = options.tool_choice.as_ref();
    if let Some(choice) = choice {
        choice.validate()?;
        fields.insert("tool_choice".to_owned(), written(choice));
    }
    // Mistral cannot choose between some of the tools. So it gets only the allowed ones.
    let allowed = choice.and_then(|choice| choice.allowed.as_ref());
    let is_allowed =
        |tool: &&Tool| allowed.is_none_or(|names| names.iter().any(|name| name == tool.name()));
    let tools: Vec<_> = options.tools.iter().filter(is_allowed).map(tool).collect();
    if !tools.is_empty() {
        fields.insert("tools".to_owned(), tools.into());
    }
    Ok(())
}

fn written(choice: &ToolChoice) -> Value {
    match (choice.mode, &choice.function) {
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
