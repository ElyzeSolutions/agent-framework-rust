//! Calls of functions and their results.

use agent_framework_core::types::{
    Arguments, Content, ContentKind, FunctionCall, FunctionResult, Letters, Result, Role,
    spaced_json,
};
use serde_json::Value;

use super::item::{Item, fact, not_empty, raw_item, text};
use super::{parts, shell};

/// The item for a call. A call without an id has none: the service cannot find its result.
pub(super) fn call(
    content: &Content,
    call: &FunctionCall,
    is_loaded: bool,
) -> Result<Option<Value>> {
    if let Some(kind) = shell::replayed_call(content) {
        return shell::replay(content, Some(&call.call_id), kind).map(Some);
    }
    if let Some(item) = hosted(content, call) {
        return Ok(Some(item));
    }
    if call.call_id.is_empty() {
        tracing::warn!(tool = call.name, "a call without an id is not sent");
        return Ok(None);
    }
    let properties = &content.additional_properties;
    // The id of an item of an earlier conversation means nothing to the service.
    let live = fact(properties, "item_id", "fc_id").filter(|_| !is_loaded);
    let id = not_empty(live.and_then(Value::as_str)).unwrap_or(&call.call_id);
    let id = if id.starts_with("fc_") {
        id.to_owned()
    } else {
        format!("fc_{id}")
    };
    let item = Item::new("function_call")
        .with("call_id", call.call_id.as_str())
        .with("id", id)
        .with("name", call.name.as_str())
        .with("arguments", arguments(call.arguments.as_ref()))
        .maybe("namespace", namespace(content))
        .maybe("status", status(content, call));
    Ok(Some(item.into()))
}

/// The arguments as JSON text. The service takes nothing else.
pub(crate) fn arguments(arguments: Option<&Arguments>) -> String {
    match arguments {
        None => "{}".to_owned(),
        Some(Arguments::Text(text)) => text.clone(),
        Some(Arguments::Map(map)) => json_text(&Value::Object(map.clone())),
    }
}

fn status<'a>(content: &'a Content, call: &'a FunctionCall) -> Option<&'a str> {
    let own = not_empty(call.status.as_deref());
    own.or_else(|| text(&content.additional_properties, "status"))
}

/// The service finds a function in a namespace only when the call names it too.
fn namespace(content: &Content) -> Option<&str> {
    let name = fact(&content.additional_properties, "namespace", "namespace");
    not_empty(name.and_then(Value::as_str))
}

/// A call that the service ran itself goes back in the form in which it came.
fn hosted(content: &Content, call: &FunctionCall) -> Option<Value> {
    let properties = &content.additional_properties;
    let kind = fact(properties, "item_type", "item_type")?.as_str()?;
    if !call.hosted || !matches!(kind, "custom_tool_call" | "tool_search_call") {
        return None;
    }
    if let Some(raw) = raw_item(content).filter(|raw| raw.get("type") == Some(&kind.into())) {
        return Some(Value::Object(raw.clone()));
    }
    let property = |key: &str| {
        fact(properties, key, key)
            .filter(|value| !value.is_null())
            .cloned()
    };
    let item = Item::new(kind)
        .maybe("id", property("item_id"))
        .with("call_id", call.call_id.as_str())
        .maybe("status", status(content, call));
    let item = if kind == "custom_tool_call" {
        item.with("name", call.name.as_str())
            .with("input", arguments(call.arguments.as_ref()))
            .maybe("namespace", namespace(content))
    } else {
        item.with("arguments", call.arguments_map())
            .maybe("execution", property("execution"))
    };
    Some(item.into())
}

/// The tools that the service found go back as they came. They are no result of a function of the program.
pub(super) fn found_tools(content: &Content, result: &FunctionResult) -> Option<Value> {
    let kind = "tool_search_output";
    let properties = &content.additional_properties;
    let property = |key: &str| fact(properties, key, key).filter(|value| !value.is_null());
    if property("item_type")? != kind {
        return None;
    }
    if let Some(raw) = raw_item(content).filter(|raw| raw.get("type") == Some(&kind.into())) {
        return Some(Value::Object(raw.clone()));
    }
    let tools = result.result.clone().filter(Value::is_array);
    let status = result.status.as_deref();
    let item = Item::new(kind)
        .maybe("id", property("item_id").cloned())
        .with("call_id", result.call_id.as_str())
        .with("tools", tools.unwrap_or_else(|| Value::Array(Vec::new())))
        .maybe("status", not_empty(status))
        .maybe("execution", property("execution").cloned());
    Some(item.into())
}

/// The item for a result. The text of an exception never goes to the model, only the text of the result.
pub(crate) fn result(content: &Content, result: &FunctionResult, is_rich: bool) -> Result<Value> {
    if let Some(item) = shell::local_output(content, result) {
        return Ok(item);
    }
    let output = if is_rich {
        match rich_output(result)? {
            Some(parts) => Value::Array(parts),
            None => text_output(result.result.as_ref()),
        }
    } else {
        plain_output(result)
    };
    let item = Item::new("function_call_output")
        .with("call_id", result.call_id.as_str())
        .with("output", output);
    Ok(item.into())
}

fn text_output(result: Option<&Value>) -> Value {
    match result {
        None | Some(Value::Null) => "".into(),
        Some(Value::String(text)) => text.as_str().into(),
        Some(list @ Value::Array(parts)) if parts.iter().all(parts::is_input) => list.clone(),
        Some(value) => json_text(value).into(),
    }
}

/// The output for a service that takes only a text.
fn plain_output(result: &FunctionResult) -> Value {
    let items = result.items.as_deref().unwrap_or_default();
    let left_out = items.iter().filter(|item| is_file(item)).count();
    if left_out > 0 {
        let call_id = result.call_id.as_str();
        // Safe in a log: `left_out` is a number.
        tracing::warn!(
            call_id,
            left_out,
            "the service takes only text from a tool, so the images and files of a result are not sent"
        );
    }
    match result.result.as_ref() {
        None | Some(Value::Null) => "".into(),
        Some(Value::Array(list)) if list.is_empty() => "".into(),
        Some(Value::String(text)) => text.as_str().into(),
        Some(value) => json_text(value).into(),
    }
}

fn is_file(item: &Content) -> bool {
    matches!(
        item.kind,
        ContentKind::Data(_) | ContentKind::Uri(_) | ContentKind::HostedFile(_)
    )
}

/// A result with an image or a file is a list of parts.
fn rich_output(result: &FunctionResult) -> Result<Option<Vec<Value>>> {
    let items = result.items.as_deref().unwrap_or_default();
    if !items.iter().any(is_file) {
        return Ok(None);
    }
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        if let Some(text) = item.as_text() {
            out.push(Item::new("input_text").with("text", text).into());
        } else {
            out.extend(parts::part(&Role::USER, item)?);
        }
    }
    Ok(Some(out).filter(|parts| !parts.is_empty()))
}

/// JSON as the model knows it from the Python version.
pub(crate) fn json_text(value: &Value) -> String {
    spaced_json(value, Letters::Ascii, false)
}
