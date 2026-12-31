//! Tools, and which of them the model may use.

use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{ChatOptions, Tool, ToolChoice, ToolMode, ToolRunner};
use serde_json::{Value, json};

use super::wrong;

const FUNCTIONS: &str = "functionDeclarations";

pub(super) fn add(options: &ChatOptions, is_vertex: bool, fields: &mut JsonMap) -> Result<()> {
    let mut functions = Vec::new();
    let mut tools = Vec::new();
    let allowed = options.allowed_tools();
    for tool in &options.tools {
        match tool.runner() {
            // The list of the service is only for functions.
            ToolRunner::Service(own) if !own.contains_key(FUNCTIONS) && !allowed.has(tool) => {}
            ToolRunner::Service(own) if own.contains_key("type") => {
                tracing::warn!(
                    tool = tool.name(),
                    "Gemini does not get a tool of another provider"
                );
            }
            ToolRunner::Service(own) => tools.push(Value::Object(JsonMap::clone(own))),
            _ => functions.push(function(tool)),
        }
    }
    if !functions.is_empty() {
        tools.insert(0, json!({FUNCTIONS: functions}));
    }
    if let Some(choice) = &options.tool_choice {
        let has_function = options.tools.iter().any(|tool| match tool.runner() {
            ToolRunner::Service(own) => own.contains_key(FUNCTIONS),
            _ => allowed.has(tool),
        });
        allowed.check(!has_function)?;
        let config = json!({"functionCallingConfig": calling(choice, has_function)});
        fields.insert("toolConfig".to_owned(), config);
    }
    // The Developer API wants to be asked for the calls of its own tools when there are functions too.
    if !is_vertex && has(&tools, |name| name == FUNCTIONS) && has(&tools, |name| name != FUNCTIONS)
    {
        let config = fields.entry("toolConfig").or_insert_with(|| json!({}));
        let config = config.as_object_mut();
        let config = config.ok_or_else(|| wrong("tool_config must be a mapping."))?;
        let name = "includeServerSideToolInvocations";
        config.insert(name.to_owned(), true.into());
    }
    if !tools.is_empty() {
        fields.insert("tools".to_owned(), tools.into());
    }
    Ok(())
}

fn function(tool: &Tool) -> Value {
    let spec = tool.spec();
    let mut function = json!({"name": spec.name, "description": spec.description});
    if let Some(fields) = function.as_object_mut()
        && !spec.parameters.is_null()
    {
        let schema = Value::clone(&spec.parameters);
        fields.insert("parametersJsonSchema".to_owned(), schema);
    }
    function
}

fn has(tools: &[Value], is: impl Fn(&str) -> bool) -> bool {
    let fields = tools.iter().filter_map(Value::as_object).flatten();
    fields
        .filter(|(_, value)| !value.is_null())
        .any(|(name, _)| is(name))
}

/// `has_function`: the model may call one of the functions. An empty list means "all functions" for the service, so it never goes out.
fn calling(choice: &ToolChoice, has_function: bool) -> Value {
    let names = choice.allowed();
    let (mode, names) = match (choice.mode(), choice.function_name()) {
        (ToolMode::None, _) => ("NONE", None),
        (ToolMode::Auto, _) if names.is_none() => ("AUTO", None),
        (ToolMode::Auto, _) if !has_function => ("NONE", None),
        (ToolMode::Auto, _) => ("VALIDATED", names.map(<[String]>::to_vec)),
        (ToolMode::Required, Some(name)) => ("ANY", Some(vec![name.to_owned()])),
        (ToolMode::Required, None) => ("ANY", names.map(<[String]>::to_vec)),
    };
    match names {
        Some(names) => json!({"mode": mode, "allowedFunctionNames": names}),
        None => json!({"mode": mode}),
    }
}
