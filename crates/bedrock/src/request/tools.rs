//! The field `toolConfig`.

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{ChatOptions, Tool, ToolChoice, ToolMode, ToolRunner};
use serde_json::{Value, json};

use crate::object;

/// The tools and the choice between them. `None`: the request has no tools.
///
/// The service cannot choose between some of the tools. So it gets only the allowed ones.
pub(super) fn config(options: &ChatOptions) -> Result<Option<Value>> {
    let allowed = options.allowed_tools();
    let tools: Vec<_> = (options.tools.iter())
        .filter(|tool| allowed.has(tool))
        .collect();
    allowed.check(tools.is_empty())?;
    let choice = options.tool_choice.as_ref();
    let mode = choice.map(ToolChoice::mode);
    if tools.is_empty() && mode == Some(ToolMode::Required) {
        let text = "tool_choice='required' requires at least one tool to be configured, but no tools were provided.";
        return Err(Error::new(ErrorKind::InvalidValue, text));
    }
    // The service has no choice "none". Without tools the model cannot call one.
    if tools.is_empty() || mode == Some(ToolMode::None) {
        return Ok(None);
    }
    let tools: Vec<_> = tools.into_iter().map(tool).collect();
    let mut config = object([("tools", tools.into())]);
    let choice = match (mode, choice.and_then(|choice| choice.function_name())) {
        (None | Some(ToolMode::None), _) => return Ok(Some(config)),
        (Some(ToolMode::Auto), _) => json!({"auto": {}}),
        (Some(ToolMode::Required), None) => json!({"any": {}}),
        (Some(ToolMode::Required), Some(name)) => json!({"tool": {"name": name}}),
    };
    if let Value::Object(config) = &mut config {
        config.insert("toolChoice".to_owned(), choice);
    }
    Ok(Some(config))
}

fn tool(tool: &Tool) -> Value {
    if let ToolRunner::Service(json) = tool.runner() {
        return Value::Object((**json).clone());
    }
    let spec = tool.spec();
    let schema = if spec.parameters.is_object() {
        Value::clone(&spec.parameters)
    } else {
        json!({"type": "object", "properties": {}})
    };
    let schema = object([("json", schema)]);
    let mut out = object([("name", spec.name.as_str().into()), ("inputSchema", schema)]);
    // The service refuses an empty description.
    if let Value::Object(out) = &mut out
        && !spec.description.trim().is_empty()
    {
        out.insert("description".to_owned(), spec.description.as_str().into());
    }
    object([("toolSpec", out)])
}

/// A tool that the history has and the program does not offer any more. The service wants to know its name.
pub(super) fn known(name: &str) -> Value {
    json!({"toolSpec": {"name": name, "inputSchema": {"json": {"type": "object"}}}})
}
