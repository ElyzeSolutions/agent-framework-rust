//! One message as an entry of a list.

use agent_framework_core::stored_json;
use agent_framework_types::{Message, Result};
use tracing::warn;

/// The JSON of all messages. One that nobody could read again is an error, before anything is written.
pub(super) fn write(messages: &[Message]) -> Result<Vec<String>> {
    let row = |message| Ok(stored_json(message)?.to_string());
    messages.iter().map(row).collect()
}

/// A message, or nothing for an entry of another program. One bad entry must not hide the whole conversation.
pub(super) fn read(row: &[u8]) -> Option<Message> {
    let message = serde_json::from_slice(row);
    if let Err(error) = &message {
        // The text of the error can repeat a part of the message.
        warn!(
            line = error.line(),
            column = error.column(),
            "A history in Redis has an entry that is not a message. It is left out."
        );
    }
    message.ok()
}
