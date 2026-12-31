//! One message.

use agent_framework_core::types::{Error, JsonMap, Message, Result};
use serde::Deserialize;
use serde_json::Value;

use super::super::json::{array, object};
use super::{Names, Owner, content_to_core, content_to_shared, pack, unpack};
use crate::invalid;

const NAMES: &Names = &[
    ("role", "role"),
    ("contents", "contents"),
    ("author_name", "authorName"),
    ("message_id", "messageId"),
    ("created_at", "createdAt"),
    ("additional_properties", "extensionData"),
];

/// The shared form of a message in the JSON of the framework.
pub(crate) fn message_to_shared(message: JsonMap) -> Result<JsonMap> {
    let mut target = pack(message, NAMES);
    if let Some(contents) = target.get_mut("contents") {
        let Value::Array(items) = contents.take() else {
            return Err(invalid("Expected a JSON array in a terminal response."));
        };
        let items = items.into_iter().map(content_to_shared);
        *contents = Value::Array(items.collect::<Result<_>>()?);
    }
    Ok(target)
}

/// The message for the framework. Its time and its unknown fields stay in the saved JSON, because a message has no place for them.
pub(crate) fn message_to_core(message: &JsonMap, owner: Owner) -> Result<Message> {
    let mut target = unpack(message, NAMES)?;
    target.remove("created_at");
    let contents = match message.get("contents") {
        Some(contents) => array(contents, "contents")?,
        None => &[],
    };
    let contents = contents
        .iter()
        .map(|content| content_to_core(content, owner));
    target.insert("contents".to_owned(), contents.collect::<Result<_>>()?);
    Message::deserialize(Value::Object(target)).map_err(|error: serde_json::Error| {
        // The text of the error can have a part of the message.
        invalid("A stored message has no form that this program can read.")
            .with_source(Error::other(error))
    })
}

/// The messages of an entry or an answer.
pub(crate) fn messages_to_core(parent: &JsonMap, owner: Owner) -> Result<Vec<Message>> {
    let messages = match parent.get("messages") {
        Some(messages) => array(messages, "messages")?,
        None => &[],
    };
    (messages.iter())
        .map(|message| message_to_core(object(message, "message")?, owner))
        .collect()
}
