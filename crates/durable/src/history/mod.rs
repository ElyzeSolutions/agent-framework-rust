//! The conversation in the state, as the history of an agent.
//!
//! An agent keeps its messages in the session. Before a turn, [`load`] and [`fill`] put the saved conversation there. After it,
//! [`take`] and [`save`] bring back what changed: new messages, summaries, and the marks of compaction. So each agent that keeps its
//! history in the session works without a change.
//!
//! A durable agent does all this alone. Use it for a host of your own.

mod load;
mod messages;
mod places;
mod save;
mod summary;

pub use load::load;
pub use save::{Kept, TurnEnd, save};

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Message, Result};
use agent_framework_core::{Session, stored_json};
use serde::Deserialize as _;
use serde_json::{Value, json};

use crate::invalid;

/// The name of a loaded message, while an agent works with it.
const LOADED: &str = "_durable_id";
/// The number of an input message, while an agent works with it.
const INPUT: &str = "_durable_input";
const MESSAGES: &str = "messages";

/// Gives each input message its number, so that [`save`] finds it again.
pub fn mark_inputs(messages: &mut [Message]) {
    for (number, message) in messages.iter_mut().enumerate() {
        clean(message);
        let properties = &mut message.additional_properties;
        properties.insert(INPUT.to_owned(), number.into());
    }
}

/// The number that [`mark_inputs`] gave to this message.
pub(crate) fn input_number(message: &Message) -> Option<usize> {
    let number = message.additional_properties.get(INPUT)?.as_u64()?;
    usize::try_from(number).ok()
}

/// Removes the marks of this module. A caller could send them to change what the state says.
fn clean(message: &mut Message) {
    message.additional_properties.remove(LOADED);
    message.additional_properties.remove(INPUT);
}

/// Puts the messages of a conversation into a session. `key` is the name of the history of the agent, usually
/// [`keys::HISTORY`](agent_framework_core::keys::HISTORY).
///
/// # Errors
///
/// A message has no JSON form.
pub fn fill(session: &Session, key: &str, messages: &[Message]) -> Result<()> {
    let messages: Vec<Value> = messages.iter().map(stored_json).collect::<Result<_>>()?;
    session.update::<Value, _>(key, |bag| match bag {
        Value::Object(bag) => {
            bag.insert(MESSAGES.to_owned(), messages.into());
        }
        _ => *bag = json!({MESSAGES: messages}),
    })
}

/// The messages that the session has now. `None`: the agent took them away, so nobody knows what happened to them.
///
/// # Errors
///
/// A message has no form that this program can read.
pub fn take(session: &Session, key: &str) -> Result<Option<Vec<Message>>> {
    let messages =
        session.read::<Value, _>(key, |bag| bag.and_then(|bag| bag.get(MESSAGES)).cloned())?;
    let messages = match messages {
        None => return Ok(None),
        Some(Value::Array(messages)) => messages,
        Some(_) => return Err(invalid("Durable history working buffer must be a list.")),
    };
    let read = |message| {
        Message::deserialize(message).map_err(|_| {
            // The text of the error can have a part of the message.
            let text = "The history in the session has a message that cannot be read.";
            Error::new(ErrorKind::Storage, text)
        })
    };
    messages
        .into_iter()
        .map(read)
        .collect::<Result<_>>()
        .map(Some)
}

/// The session for the state, without the messages: they are in the conversation. `old` is the saved session. Its fields that this
/// version does not know stay.
///
/// # Errors
///
/// A value of the session has no JSON form.
pub fn session_json(session: &Session, key: &str, old: Option<&JsonMap>) -> Result<JsonMap> {
    let json = serde_json::to_value(session).map_err(|_| {
        // The text of the error can have a part of the session.
        Error::new(ErrorKind::Storage, "The session cannot be written as JSON.")
    })?;
    let Value::Object(mut json) = json else {
        return Err(invalid("A session must be a JSON object."));
    };
    if let Some(state) = json.get_mut("state").and_then(Value::as_object_mut)
        && let Some(bag) = state.get_mut(key).and_then(Value::as_object_mut)
    {
        bag.remove(MESSAGES);
        if bag.is_empty() {
            state.remove(key);
        }
    }
    for (name, value) in old.into_iter().flatten() {
        if !["type", "session_id", "service_session_id", "state"].contains(&name.as_str()) {
            json.entry(name.as_str()).or_insert_with(|| value.clone());
        }
    }
    Ok(json)
}
