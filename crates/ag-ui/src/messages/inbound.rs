//! Messages of the client become messages of the framework.

use std::collections::HashMap;

use agent_framework_core::types::{
    Arguments, Content, FunctionCall, JsonMap, Message, Result, ToolOutput,
};
use serde_json::{Value, json};

use super::Sourced;
use super::approval_payload::{Answer, answer};
use super::content::read_content;
use super::host_payload::{
    HOST_PAYLOAD, HOST_PAYLOAD_OMITTED, MODEL_CONTENT, is_mcp_result, read_model_items, safe_text,
};
use super::role::{framework_role, protocol_role};
use super::sent::clean_sent_items;
use crate::json::{first, first_text, is_filled, read_object, text_of};

/// The property of an approval response that says if the decision was a real `true` or `false`.
pub(crate) const DECISION_IS_BOOLEAN: &str = "_ag_ui_approval_decision_is_boolean";

/// Reads messages of the protocol.
///
/// A message of the tool with a JSON object that has `accepted` is the answer of a person to an approval. When the
/// person changed arguments, the call in `messages` gets them too, because the screen shows it.
///
/// The result of an MCP tool that a client sent can have only texts and media with an address. `messages` loses its other parts.
///
/// # Errors
///
/// A medium has an address that is not allowed. See [`read_medium`](super::read_medium).
pub fn read_messages(messages: &mut [Sourced<JsonMap>]) -> Result<Vec<Sourced<Message>>> {
    let mut reader = Reader::default();
    for index in 0..messages.len() {
        let Some(raw) = messages.get_mut(index) else {
            break;
        };
        if !raw.from_store {
            clean_sent_items(&mut raw.message);
        }
        let role = protocol_role(raw.message.get("role"));
        let from_store = raw.from_store;
        let (message, change) = match role {
            // Reasoning is for the screen only.
            "reasoning" => continue,
            "tool" => reader.tool(&raw.message),
            _ => (other(&raw.message, role)?, None),
        };
        reader.add(message.with_id_of(&raw.message), from_store);
        if let Some((call_id, arguments)) = change {
            reader.change_raw_call(messages, &call_id, arguments);
        }
    }
    Ok(reader.read.into_iter().flatten().collect())
}

/// The same for messages without a source: all of them come from the client.
///
/// # Errors
///
/// See [`read_messages`].
pub fn messages_from_json(messages: Vec<JsonMap>) -> Result<Vec<Message>> {
    let mut messages: Vec<_> = messages.into_iter().map(Sourced::sent).collect();
    let read = read_messages(&mut messages)?;
    Ok(read.into_iter().map(|read| read.message).collect())
}

trait WithId {
    fn with_id_of(self, raw: &JsonMap) -> Self;
}

impl WithId for Message {
    fn with_id_of(mut self, raw: &JsonMap) -> Self {
        self.message_id = raw.get("id").filter(|id| !id.is_null()).map(text_of);
        self
    }
}

/// The place of a call: message, content.
pub(super) type Place = (usize, usize);

/// A change of the arguments of a call in the messages of the protocol.
pub(super) type RawChange = Option<(String, JsonMap)>;

/// What was read, with an index: a long conversation must not take square time.
#[derive(Default)]
pub(super) struct Reader {
    /// A place without a message is a result that an answer took back.
    pub read: Vec<Option<Sourced<Message>>>,
    /// The calls of the assistant, by their id.
    pub calls: HashMap<String, Vec<Place>>,
    /// The messages with results, by the id of the call.
    pub results: HashMap<String, Vec<usize>>,
    /// The calls in the messages of the protocol, by their id. Built when it is needed first.
    raw_calls: Option<HashMap<String, Place>>,
}

impl Reader {
    fn add(&mut self, message: Message, from_store: bool) {
        let position = self.read.len();
        let is_assistant = message.role == "assistant";
        for (part, content) in message.contents.iter().enumerate() {
            if let Some(call) = content.as_function_call().filter(|_| is_assistant) {
                let places = self.calls.entry(call.call_id.clone()).or_default();
                places.push((position, part));
            } else if let Some(result) = content.as_function_result() {
                let places = self.results.entry(result.call_id.clone()).or_default();
                places.push(position);
            }
        }
        self.read.push(Some(Sourced {
            message,
            from_store,
        }));
    }

    fn tool(&mut self, raw: &JsonMap) -> (Message, RawChange) {
        let names = ["tool_call_id", "toolCallId", "actionExecutionId"];
        let call_id = first_text(raw, &names).unwrap_or_default();
        let content = raw
            .get("content")
            .filter(|content| !content.is_null())
            .or_else(|| raw.get("result"));
        if is_mcp_result(raw) {
            let items = read_model_items(raw.get(MODEL_CONTENT)).unwrap_or_else(|| {
                let payload = raw.get(HOST_PAYLOAD).or(content);
                vec![Content::text(safe_text(
                    payload.and_then(read_object).as_ref(),
                ))]
            });
            return (result(call_id, items), None);
        }
        let output = match content {
            None => Value::from(""),
            Some(Value::String(_) | Value::Object(_) | Value::Array(_)) => {
                content.cloned().unwrap_or_default()
            }
            Some(other) => text_of(other).into(),
        };
        // The text for the model can look like an answer. It is none.
        if raw.get(HOST_PAYLOAD_OMITTED) != Some(&Value::Bool(true))
            && let Some(payload) = read_object(&output).filter(|it| it.contains_key("accepted"))
        {
            return match answer(self, &call_id, payload) {
                Answer::Decision { response, change } => {
                    (Message::new("user".into(), vec![*response]), change)
                }
                Answer::NoCall(payload) => {
                    let text = match output {
                        Value::String(text) => text,
                        _ => crate::json::written_object(&payload),
                    };
                    let message = Message::user(text)
                        .with_property("is_tool_result", true)
                        .with_property("tool_call_id", call_id);
                    (message, None)
                }
            };
        }
        (result(call_id, output), None)
    }

    /// Writes changed arguments into the call that the screen shows.
    fn change_raw_call(
        &mut self,
        messages: &mut [Sourced<JsonMap>],
        call_id: &str,
        arguments: JsonMap,
    ) {
        let index = self.raw_calls.get_or_insert_with(|| raw_calls(messages));
        let Some((message, position)) = index.get(call_id).copied() else {
            return;
        };
        let Some(raw) = messages.get_mut(message) else {
            return;
        };
        let name = calls_field(&raw.message);
        let function = name
            .and_then(|name| raw.message.get_mut(name))
            .and_then(|calls| calls.get_mut(position))
            .and_then(|call| call.get_mut("function"))
            .and_then(Value::as_object_mut);
        if let Some(function) = function {
            let was_text = function.get("arguments").is_some_and(Value::is_string);
            let arguments = Value::Object(arguments);
            let arguments = if was_text {
                crate::json::written(&arguments).into()
            } else {
                arguments
            };
            function.insert("arguments".to_owned(), arguments);
        }
    }
}

/// The name of the field with the calls of a message.
pub(super) fn calls_field(message: &JsonMap) -> Option<&'static str> {
    ["tool_calls", "toolCalls"]
        .into_iter()
        .find(|name| message.get(*name).is_some_and(is_filled))
}

fn raw_calls(messages: &[Sourced<JsonMap>]) -> HashMap<String, Place> {
    let mut index = HashMap::new();
    for (position, raw) in messages.iter().enumerate() {
        let calls = calls_field(&raw.message).and_then(|name| raw.message.get(name)?.as_array());
        for (part, call) in calls.into_iter().flatten().enumerate() {
            if let Some(id) = call.get("id") {
                index.entry(text_of(id)).or_insert((position, part));
            }
        }
    }
    index
}

fn result(call_id: impl Into<String>, output: impl Into<ToolOutput>) -> Message {
    Message::tool(vec![Content::function_result(call_id, output)])
}

/// A message that has not the role `tool`.
fn other(raw: &JsonMap, role: &str) -> Result<Message> {
    if raw.contains_key("actionExecutionId") || raw.contains_key("actionName") {
        let names = ["toolCallId", "tool_call_id", "actionExecutionId"];
        let output = raw.get("result").or_else(|| raw.get("content"));
        return Ok(result(
            first_text(raw, &names).unwrap_or_default(),
            output.cloned().unwrap_or_else(|| json!("")),
        ));
    }
    if let Some(calls) = calls_field(raw).and_then(|name| raw.get(name)) {
        let mut contents = match first(raw, &["content"]) {
            Some(content) => read_content(content)?,
            None => Vec::new(),
        };
        let calls = calls.as_array().into_iter().flatten();
        contents.extend(calls.filter_map(read_call));
        return Ok(Message::new("assistant".into(), contents));
    }
    let approvals = first(raw, &["function_approvals"]).and_then(Value::as_array);
    let mut contents = match approvals {
        Some(approvals) => approvals.iter().filter_map(read_approval).collect(),
        None => read_content(raw.get("content").unwrap_or(&json!("")))?,
    };
    if contents.is_empty() {
        contents.push(Content::text(""));
    }
    Ok(Message::new(framework_role(role), contents))
}

fn read_arguments(arguments: Option<&Value>) -> Option<Arguments> {
    match arguments? {
        Value::Null => None,
        Value::String(text) => Some(Arguments::Text(text.clone())),
        Value::Object(fields) => Some(Arguments::Map(fields.clone())),
        other => Some(Arguments::Text(crate::json::written(other))),
    }
}

fn read_call(call: &Value) -> Option<Content> {
    if call.get("type")? != "function" {
        return None;
    }
    let function = call.get("function").and_then(Value::as_object);
    let text = |value: Option<&Value>| value.map_or_else(String::new, text_of);
    let read = FunctionCall {
        call_id: text(call.get("id")),
        name: text(function.and_then(|function| function.get("name"))),
        arguments: read_arguments(function.and_then(|function| function.get("arguments"))),
        ..FunctionCall::default()
    };
    Some(read.into())
}

/// An entry of `function_approvals`. Only a real `true` is a yes.
fn read_approval(approval: &Value) -> Option<Content> {
    let approval = approval.as_object()?;
    let text = |name: &str| approval.get(name).map_or_else(String::new, text_of);
    let call = FunctionCall {
        call_id: text("call_id"),
        name: text("name"),
        arguments: Some(
            read_arguments(approval.get("arguments"))
                .unwrap_or_else(|| Arguments::Map(JsonMap::new())),
        ),
        id: first_text(approval, &["function_call_id", "id"]),
        ..FunctionCall::default()
    };
    let decision = approval.get("approved");
    let response = Content::approval_response(
        text("id"),
        decision == Some(&Value::Bool(true)),
        Some(call.into()),
    );
    Some(response.with_property(DECISION_IS_BOOLEAN, decision.is_some_and(Value::is_boolean)))
}
