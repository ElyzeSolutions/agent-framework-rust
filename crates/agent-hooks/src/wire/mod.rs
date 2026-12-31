//! From the values of the framework to the JSON of the contract, and back.
//!
//! Each point has one module for both ways. A value that no hook changed never comes here: the framework keeps its own. A change that
//! has no meaning for the framework is an error, so the run ends and does not go on with the old value.

mod input;
mod messages;
mod output;
mod request;
mod response;
mod tool;

use agent_framework_core::types::{
    Arguments, Content, Error, ErrorKind, FunctionCall, JsonMap, Message, Role,
};
use serde_json::{Value, json};

pub(crate) use input::{input_to_wire, write_input};
pub(crate) use output::{output_to_wire, write_output};
pub(crate) use request::write_request;
pub(crate) use response::{response_to_wire, usage_to_wire, write_response};
pub(crate) use tool::{arguments_after, result_to_wire, service_field, tool_name, write_result};

/// A change of a hook that the framework cannot use.
pub(crate) fn unusable(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::Middleware, text)
}

/// The role of a message. The contract has no message without one.
fn role_or<'a>(role: &'a str, other: &'a str) -> &'a str {
    if role.is_empty() { other } else { role }
}

/// One plain text is a string, so a hook that searches a text finds it. Everything else is a list with all fields of each part.
fn contents_to_wire<'a>(contents: impl IntoIterator<Item = &'a Content>) -> Value {
    let contents: Vec<&Content> = contents.into_iter().collect();
    if let [one] = contents.as_slice()
        && let Some(text) = one.as_text()
    {
        return Value::from(text);
    }
    let parts = contents.into_iter().map(|one| Value::Object(one.to_json()));
    parts.collect()
}

/// A message as each point except `input` shows it.
pub(crate) fn message_to_wire(message: &Message) -> Value {
    json!({
        "role": role_or(message.role.as_str(), Role::USER.as_str()),
        "content": contents_to_wire(&message.contents),
    })
}

/// Reads the content that a hook made.
fn contents_from_wire(value: &Value, point: &str) -> Result<Vec<Content>, Error> {
    let items = match value {
        Value::Null => return Ok(Vec::new()),
        Value::String(text) => return Ok(vec![Content::text(text)]),
        Value::Object(_) => std::slice::from_ref(value),
        Value::Array(items) => items,
        _ => {
            return Err(unusable(format!(
                "agent-hooks {point} transform produced an unsupported content value type."
            )));
        }
    };
    let read = |item: &Value| match item {
        Value::String(text) => Ok(Content::text(text)),
        Value::Object(fields) if fields.contains_key("type") => Content::from_json(fields.clone())
            .map_err(|_| {
                // The cause can name what the hook wrote, and that can be a text of the conversation.
                unusable(format!(
                    "agent-hooks {point} transform produced an undecodable content item."
                ))
            }),
        _ => Err(unusable(format!(
            "agent-hooks {point} transform produced an unsupported content item."
        ))),
    };
    items.iter().map(read).collect()
}

/// The role that a hook wrote in a message, or the usual one.
fn role_from_wire(item: &JsonMap, usual: &str, point: &str) -> Result<Role, Error> {
    match item.get("role") {
        None | Some(Value::Null) => Ok(usual.to_owned().into()),
        Some(Value::String(role)) => Ok(role_or(role, usual).to_owned().into()),
        Some(_) => Err(unusable(format!(
            "agent-hooks {point} transform produced a message with a role that is not a text."
        ))),
    }
}

/// The arguments of a call as an object. A text that is no object stays whole under one name.
fn call_arguments(call: &FunctionCall) -> JsonMap {
    match &call.arguments {
        None => JsonMap::new(),
        Some(Arguments::Map(map)) => map.clone(),
        Some(Arguments::Text(text)) => match serde_json::from_str(text) {
            Ok(Value::Object(map)) => map,
            _ => JsonMap::from_iter([("raw_arguments".to_owned(), Value::from(text.as_str()))]),
        },
    }
}

/// True for a call that this program or its host runs. A call that the service ran is a part of the answer.
fn is_own_call(content: &Content) -> bool {
    let call = content.as_function_call();
    call.is_some_and(|call| !call.informational_only && !call.hosted)
}
