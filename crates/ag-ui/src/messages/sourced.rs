//! Where a message comes from.

use agent_framework_core::types::{JsonMap, Message};

/// A message, and the fact if the server had it stored or a client sent it.
///
/// The fact is a part of the value, so no field of a client can claim it.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Sourced<T> {
    /// The message.
    pub message: T,
    /// The server had this message stored.
    pub from_store: bool,
}

impl<T> Sourced<T> {
    /// A message that the server had stored.
    pub const fn stored(message: T) -> Self {
        Self {
            message,
            from_store: true,
        }
    }

    /// A message of a client.
    pub const fn sent(message: T) -> Self {
        Self {
            message,
            from_store: false,
        }
    }
}

impl From<Message> for Sourced<Message> {
    fn from(message: Message) -> Self {
        Self::sent(message)
    }
}

impl From<JsonMap> for Sourced<JsonMap> {
    fn from(message: JsonMap) -> Self {
        Self::sent(message)
    }
}
