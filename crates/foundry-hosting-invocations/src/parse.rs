//! Reads the default form of a body.

use agent_framework_core::types::{Content, Message, Result, Role};
use agent_framework_foundry_hosting::{ExtraFields, InvalidHostedRequest, ParsedAgentRequest};
use serde_json::{Map, Value};

use crate::request::InvocationRequest;

type Read<T> = std::result::Result<T, InvalidHostedRequest>;

const FIELDS: [&str; 4] = ["background", "messages", "responses", "stream"];
const TEXT_ONLY: &str = "Default messages support text only; use parse_input for other content.";

fn refuse<T>(text: &str) -> Read<T> {
    Err(InvalidHostedRequest::new(text))
}

/// Reads one turn. Options for the run are never in it: a caller could change the agent with them.
pub(crate) fn default_turn(
    request: &InvocationRequest,
    extra: ExtraFields,
) -> Result<ParsedAgentRequest> {
    let body: Value = request.json()?;
    Ok(read(&body, extra)?)
}

fn read(body: &Value, extra: ExtraFields) -> Read<ParsedAgentRequest> {
    let Some(body) = body.as_object() else {
        return refuse("The invocation must be a JSON object.");
    };
    let (messages, responses) = (body.get("messages"), body.get("responses"));
    if messages.is_some() && responses.is_some() {
        return refuse("Send messages or responses, not both.");
    }
    if messages.is_none() && responses.is_none() {
        return refuse("messages is required.");
    }
    let stream = switch(body, "stream")?;
    let background = switch(body, "background")?;
    let others = body.keys().map(String::as_str);
    extra.check(others.filter(|name| !FIELDS.contains(name)), "Invocations")?;
    let messages = match (messages, responses) {
        (_, Some(responses)) => vec![replies(responses)?],
        (Some(messages), None) => input(messages)?,
        (None, None) => Vec::new(),
    };
    let turn = ParsedAgentRequest::new(messages).with_stream(stream);
    Ok(turn.with_background(background))
}

fn switch(body: &Map<String, Value>, name: &str) -> Read<bool> {
    match body.get(name) {
        None => Ok(false),
        Some(Value::Bool(value)) => Ok(*value),
        Some(_) => refuse(&format!("{name} must be a boolean.")),
    }
}

fn input(value: &Value) -> Read<Vec<Message>> {
    match value {
        Value::Array(items) if items.is_empty() => refuse("messages must not be empty."),
        Value::Array(items) => items.iter().map(message).collect(),
        one => Ok(vec![message(one)?]),
    }
}

/// One message of the person. Only its text stays: a name or a property could look like one of the program.
fn message(value: &Value) -> Read<Message> {
    if let Some(text) = value.as_str() {
        return Ok(Message::user(text));
    }
    let item = value.as_object();
    if let Some(item) = item.filter(|item| item.contains_key("role")) {
        return serialized(item);
    }
    match item.and_then(|item| item.get("type").map(|kind| (item, kind))) {
        Some((item, kind)) if kind == "text" => match item.get("text").and_then(Value::as_str) {
            Some(text) => Ok(Message::user(text)),
            None => refuse("Default text content must contain a string."),
        },
        Some(_) => refuse(TEXT_ONLY),
        None => {
            refuse("messages must be a string, a message or content object, or a list of them.")
        }
    }
}

fn serialized(item: &Map<String, Value>) -> Read<Message> {
    if item.get("role").and_then(Value::as_str) != Some("user") {
        return refuse(
            "Default messages must have the user role; use parse_input for other roles.",
        );
    }
    if item.contains_key("content") {
        return refuse(
            "Use 'contents' for serialized messages, or supply parse_input for other shapes.",
        );
    }
    // The text of the parser is about the framework, not about the mistake of the caller.
    let Ok(message) = serde_json::from_value::<Message>(Value::Object(item.clone())) else {
        return refuse("messages contains an invalid serialized message.");
    };
    let texts = message.contents.iter().map(Content::as_text);
    let texts: Option<Vec<_>> = texts.map(|text| text.map(Content::text)).collect();
    match texts {
        Some(texts) => Ok(Message::new(Role::USER, texts)),
        None => refuse(TEXT_ONLY),
    }
}

/// The answers to open questions. The host compares them with the session later.
fn replies(value: &Value) -> Read<Message> {
    let Some(all) = value.as_object().filter(|all| !all.is_empty()) else {
        return refuse("responses must be a non-empty object keyed by pending request IDs.");
    };
    let reply = |(id, decision): (&String, &Value)| {
        if id.is_empty() {
            return refuse("Each response needs a non-empty request ID.");
        }
        let decision = decision.as_object().filter(|decision| decision.len() == 1);
        let approved = decision.and_then(|decision| decision.get("approved")?.as_bool());
        match approved {
            Some(approved) => Ok(Content::approval_response(id, approved, None)),
            None => refuse("Each response must contain exactly one boolean approved field."),
        }
    };
    let replies: Read<Vec<_>> = all.iter().map(reply).collect();
    Ok(Message::new(Role::USER, replies?))
}
