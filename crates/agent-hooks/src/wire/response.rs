//! `post_model_call`: the answer of the model.

use std::collections::{HashMap, HashSet};

use agent_framework_core::types::{
    ChatResponse, Content, Error, FinishReason, JsonMap, Message, Raw, Role, UsageDetails,
};
use serde_json::{Value, json};

use super::{
    call_arguments, contents_from_wire, contents_to_wire, is_own_call, role_from_wire, role_or,
    unusable,
};

const POINT: &str = "post_model_call";

/// The parts of the answer as a hook sees them.
pub(crate) struct ResponseWire {
    /// Everything except the calls that this program runs. A call that the service ran is here: no other point shows it.
    pub(crate) content: Value,
    /// The calls that this program runs. `pre_tool_call` comes for each of them.
    pub(crate) tool_calls: Vec<Value>,
    pub(crate) finish_reason: String,
}

pub(crate) fn response_to_wire(response: &ChatResponse) -> ResponseWire {
    let reason = response.finish_reason.as_ref().map(FinishReason::as_str);
    ResponseWire {
        content: content_to_wire(&response.messages),
        tool_calls: calls_to_wire(&response.messages),
        finish_reason: role_or(reason.unwrap_or_default(), "stop").to_owned(),
    }
}

fn content_to_wire(messages: &[Message]) -> Value {
    let mut parts = Vec::new();
    for message in messages {
        let mut visible = message
            .contents
            .iter()
            .filter(|one| !is_own_call(one))
            .peekable();
        if visible.peek().is_some() {
            let role = role_or(message.role.as_str(), Role::USER.as_str());
            parts.push(json!({ "role": role, "content": contents_to_wire(visible) }));
        }
    }
    if let [one] = parts.as_mut_slice()
        && let Some(text @ Value::String(_)) = one.get_mut("content")
    {
        return text.take();
    }
    if parts.is_empty() {
        Value::Null
    } else {
        Value::Array(parts)
    }
}

fn calls_to_wire(messages: &[Message]) -> Vec<Value> {
    let contents = messages.iter().flat_map(|message| &message.contents);
    let calls = contents.filter(|content| is_own_call(content));
    let calls = calls.filter_map(Content::as_function_call);
    let calls = calls
        .map(|call| json!({ "id": call.call_id, "name": call.name, "args": call_arguments(call) }));
    calls.collect()
}

/// The counts that the service measured. A count of 0 is a count; a missing one is not there.
pub(crate) fn usage_to_wire(usage: Option<&UsageDetails>) -> Option<Value> {
    let counts = usage?
        .iter()
        .filter_map(|(name, count)| Some((name.to_owned(), count?.into())));
    let counts: JsonMap = counts.collect();
    (!counts.is_empty()).then_some(Value::Object(counts))
}

/// Writes what a hook made of the answer. After an error the answer is only for the bin: the run ends.
pub(crate) fn write_response(
    response: &mut ChatResponse,
    before: &Value,
    after: &Value,
) -> Result<(), Error> {
    let Value::Object(after) = after else {
        return Err(unusable(
            "agent-hooks post_model_call transform must produce a response object.",
        ));
    };
    let is_changed = |name: &str| Some(field(after, name)) != before.get(name);
    if is_changed("finish_reason") {
        let Value::String(reason) = field(after, "finish_reason") else {
            return Err(unusable(
                "agent-hooks post_model_call transform must keep finish_reason a string.",
            ));
        };
        response.finish_reason = Some(reason.clone().into());
    }
    if is_changed("tool_calls") {
        write_calls(&mut response.messages, field(after, "tool_calls"))?;
    }
    if is_changed("content") {
        write_content(&mut response.messages, field(after, "content"))?;
    }
    response.raw = Raw::default();
    for message in &mut response.messages {
        message.raw = Raw::default();
    }
    Ok(())
}

/// What a hook left out is gone.
fn field<'a>(target: &'a JsonMap, name: &str) -> &'a Value {
    target.get(name).unwrap_or(&Value::Null)
}

/// One call that a hook wrote.
struct WireCall<'a> {
    id: &'a str,
    name: &'a str,
    arguments: &'a JsonMap,
}

/// Reads all calls before one of them changes something. Two calls with one id would be one call afterwards, so they are an error.
fn read_calls(after: &Value) -> Result<Vec<WireCall<'_>>, Error> {
    let Value::Array(items) = after else {
        return Err(unusable(
            "agent-hooks post_model_call transform must keep tool_calls a list.",
        ));
    };
    let mut ids = HashSet::new();
    let mut calls = Vec::with_capacity(items.len());
    for item in items {
        let text = |name: &str| {
            let value = item.get(name).and_then(Value::as_str);
            value.filter(|value| !value.is_empty())
        };
        if item.get("id").is_none() || item.get("name").is_none() {
            return Err(unusable(
                "agent-hooks post_model_call transform produced a tool call without id/name.",
            ));
        }
        let id = text("id").ok_or_else(|| {
            unusable("agent-hooks post_model_call transform must give each tool call a non-empty string id.")
        })?;
        let name = text("name").ok_or_else(|| {
            unusable("agent-hooks post_model_call transform must keep each tool call's name a non-empty string.")
        })?;
        let arguments = item.get("args").and_then(Value::as_object).ok_or_else(|| {
            unusable(
                "agent-hooks post_model_call transform must keep each tool call's args an object.",
            )
        })?;
        if !ids.insert(id) {
            return Err(unusable(
                "agent-hooks post_model_call transform produced two tool calls with the same id.",
            ));
        }
        calls.push(WireCall {
            id,
            name,
            arguments,
        });
    }
    Ok(calls)
}

/// The calls of the list are the calls of the answer. A call that did not change stays as the provider wrote it.
fn write_calls(messages: &mut Vec<Message>, after: &Value) -> Result<(), Error> {
    let calls = read_calls(after)?;
    let by_id: HashMap<&str, &WireCall<'_>> = calls.iter().map(|call| (call.id, call)).collect();
    let mut known = HashSet::new();
    for message in messages.iter_mut() {
        message.contents.retain_mut(|content| {
            if !is_own_call(content) {
                return true;
            }
            let id = content.as_function_call().map(|call| call.call_id.clone());
            let id = id.unwrap_or_default();
            let Some(wire) = by_id.get(id.as_str()) else {
                return false;
            };
            // The provider can use an id two times. Then the hook allowed one call, not two.
            known.insert(wire.id) && write_call(content, wire)
        });
    }
    let added = calls.iter().filter(|call| !known.contains(call.id));
    let added =
        added.map(|call| Content::function_call(call.id, call.name, call.arguments.clone()));
    add_calls(messages, added.collect());
    Ok(())
}

/// Always true: the call stays.
fn write_call(content: &mut Content, wire: &WireCall<'_>) -> bool {
    let is_same = content
        .as_function_call()
        .is_some_and(|call| call.name == wire.name && call_arguments(call) == *wire.arguments);
    if !is_same {
        if let Some(call) = content.as_function_call_mut() {
            wire.name.clone_into(&mut call.name);
            call.arguments = Some(wire.arguments.clone().into());
        }
        content.raw = Raw::default();
    }
    true
}

/// Puts calls into the last message of the model.
fn add_calls(messages: &mut Vec<Message>, calls: Vec<Content>) {
    if calls.is_empty() {
        return;
    }
    let mut from_the_end = messages.iter_mut().rev();
    match from_the_end.find(|message| message.role == Role::ASSISTANT) {
        Some(message) => message.contents.extend(calls),
        None => messages.push(Message::new(Role::ASSISTANT, calls)),
    }
}

/// Makes the messages new. The calls of this program stay: only `tool_calls` can change them.
fn write_content(messages: &mut Vec<Message>, after: &Value) -> Result<(), Error> {
    let mut new = match after {
        Value::Null => Vec::new(),
        Value::String(text) => vec![Message::assistant(text)],
        Value::Array(items) => {
            let read = |item: &Value| {
                let content = item
                    .as_object()
                    .and_then(|item| Some((item, item.get("content")?)));
                let (fields, content) = content.ok_or_else(|| {
                    unusable("agent-hooks post_model_call transform produced content without role/content.")
                })?;
                let role = role_from_wire(fields, Role::ASSISTANT.as_str(), POINT)?;
                Ok(Message::new(role, contents_from_wire(content, POINT)?))
            };
            items.iter().map(read).collect::<Result<Vec<_>, Error>>()?
        }
        _ => {
            return Err(unusable(
                "agent-hooks post_model_call transform produced unsupported content.",
            ));
        }
    };
    let old = std::mem::take(messages);
    let calls = old.into_iter().flat_map(|message| message.contents);
    let calls: Vec<Content> = calls.filter(is_own_call).collect();
    if new
        .last()
        .is_none_or(|message| message.role != Role::ASSISTANT)
        && !calls.is_empty()
    {
        new.push(Message::new(Role::ASSISTANT, Vec::new()));
    }
    add_calls(&mut new, calls);
    *messages = new;
    Ok(())
}
