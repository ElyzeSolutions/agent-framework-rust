//! The input of an agent.

use agent_framework_core::types::{Content, Error, ErrorKind, Message, Result, Role};
use serde_json::Value;

use super::approvals::{Answering, Approvals};
use super::part::read_part;
use crate::json::Json as _;

/// The roles that a caller can give to a message.
const ROLES: [&str; 4] = ["user", "assistant", "system", "developer"];

fn wrong(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}

/// True for a message of the service of `OpenAI`, also without its type.
fn is_message(item: &Value) -> bool {
    match item.at("type") {
        Value::Null => item.get("role").is_some() && item.get("content").is_some(),
        kind => kind == "message",
    }
}

/// True for a list of messages in the form of the service of `OpenAI`.
#[must_use]
pub fn is_message_list(input: &Value) -> bool {
    let first = input.as_array().and_then(|items| items.first());
    first.is_some_and(is_message)
}

/// Reads the input of a run of an agent.
///
/// # Errors
///
/// A message has an unknown role, or no content that an agent understands. Then all questions stay open.
pub fn read_input(
    input: &Value,
    conversation: Option<&str>,
    approvals: &Approvals,
) -> Result<Vec<Message>> {
    match input {
        Value::Array(items) => read_messages(items, conversation, approvals),
        other => Ok(vec![Message::user(plain_text(other))]),
    }
}

/// Reads a list of messages. An item that is no message is left out.
///
/// # Errors
///
/// The same as for [`read_input`].
pub fn read_messages(
    items: &[Value],
    conversation: Option<&str>,
    approvals: &Approvals,
) -> Result<Vec<Message>> {
    approvals.answer(conversation, |answering| {
        let items = items.iter().filter(|item| is_message(item));
        let messages: Vec<Message> = items
            .map(|item| read_message(item, answering))
            .collect::<Result<_>>()?;
        if messages.is_empty() {
            return Err(wrong(
                "OpenAI input did not contain any supported message content",
            ));
        }
        Ok(messages)
    })
}

fn read_message(item: &Value, answering: &mut Answering<'_>) -> Result<Message> {
    let role = item.get("role").map_or(Some("user"), Value::as_str);
    let role = role.filter(|role| ROLES.contains(role)).ok_or_else(|| {
        let role = item.at("role").to_string();
        let role: String = role.chars().take(100).collect();
        wrong(format!("Unsupported OpenAI input message role: {role}"))
    })?;
    let contents: Vec<Content> = match item.at("content") {
        Value::String(text) => vec![Content::text(text)],
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| read_content(part, answering))
            .collect(),
        _ => Vec::new(),
    };
    if contents.is_empty() {
        return Err(wrong(
            "OpenAI input message did not contain any supported message content",
        ));
    }
    Ok(Message::new(Role::from(role.to_owned()), contents))
}

fn read_content(part: &Value, answering: &mut Answering<'_>) -> Option<Content> {
    if part.at("type") == "function_approval_response" {
        // Only a real `true` is a yes.
        let approved = part.at("approved").as_bool().unwrap_or(false);
        return answering.answer(part.at("request_id").as_str().unwrap_or_default(), approved);
    }
    read_part(part)
}

/// The text of an input that is no list: a text, or the first field that usually holds one, or else the JSON.
pub(super) fn plain_text(input: &Value) -> String {
    let as_text = |value: &Value| {
        value
            .as_str()
            .map_or_else(|| value.to_string(), str::to_owned)
    };
    let fields = ["message", "text", "input", "content", "query"];
    let field = fields.iter().find_map(|name| input.get(*name));
    as_text(field.unwrap_or(input))
}
