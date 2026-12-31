//! `pre_tool_call` and `post_tool_call`: the arguments and the result of a tool.

use agent_framework_core::types::{Content, Error, JsonMap};
use agent_framework_core::{IntoToolOutput as _, Tool, ToolRunner};
use serde_json::Value;

use super::unusable;

/// The name of a tool. A tool of the service can have only a type.
pub(crate) fn tool_name(tool: &Tool) -> &str {
    let ToolRunner::Service(service) = tool.runner() else {
        return tool.name();
    };
    let name = service_field(service, "name").or_else(|| service_field(service, "type"));
    name.unwrap_or_else(|| tool.name())
}

/// A text in the definition of a tool of the service. Some services put it into `function`.
pub(crate) fn service_field<'a>(service: &'a JsonMap, name: &str) -> Option<&'a str> {
    let function = service.get("function").and_then(Value::as_object);
    let mut places = function.into_iter().chain([service]);
    let text = places.find_map(|place| place.get(name)?.as_str());
    text.filter(|text| !text.is_empty())
}

/// The arguments that a hook made.
pub(crate) fn arguments_after(after: Value) -> Result<JsonMap, Error> {
    match after {
        Value::Object(arguments) => Ok(arguments),
        _ => Err(unusable(
            "agent-hooks pre_tool_call transform must produce an arguments object.",
        )),
    }
}

/// What the model reads: a text as a string, one part as itself, several parts as a list.
pub(crate) fn result_to_wire(output: Option<&[Content]>) -> Value {
    match output {
        None => Value::Null,
        Some([one]) => content_to_wire(one),
        Some(parts) => parts.iter().map(content_to_wire).collect(),
    }
}

fn content_to_wire(content: &Content) -> Value {
    if let Some(text) = content.as_text() {
        return Value::from(text);
    }
    let Some(result) = content.as_function_result() else {
        return Value::Object(content.to_json());
    };
    match (&result.result, &result.items) {
        (Some(value), _) => value.clone(),
        (None, Some(items)) => items.iter().map(content_to_wire).collect(),
        (None, None) => Value::Null,
    }
}

/// The parts for the result that a hook made. A list of the same length keeps the parts that did not change, so an image stays an
/// image. Any other value is a new result, written as each other result of a tool.
pub(crate) fn write_result(
    original: Option<&[Content]>,
    after: Value,
) -> Result<Vec<Content>, Error> {
    if let (Some(original), Value::Array(items)) = (original, &after)
        && original.len() == items.len()
        && let Some(parts) = same_parts(original, items)
    {
        return Ok(parts);
    }
    let output = after.into_tool_output();
    output.map_err(|_| unusable("agent-hooks post_tool_call transform produced no result."))
}

/// `None` when a part that is no text changed: then the list is a value of its own.
fn same_parts(original: &[Content], items: &[Value]) -> Option<Vec<Content>> {
    let parts = original.iter().zip(items);
    let parts = parts.map(|(content, item)| match item {
        item if content_to_wire(content) == *item => Some(content.clone()),
        Value::String(text) if content.as_text().is_some() => Some(Content::text(text)),
        _ => None,
    });
    parts.collect()
}
