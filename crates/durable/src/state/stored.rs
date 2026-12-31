//! One message of an entry, as it is saved.

use std::fmt;

use agent_framework_core::types::{JsonMap, Message, Result};
use serde_json::Value;

use super::shared::{Owner, has_profile, message_to_core};

use crate::invalid;

/// The own name of a message in the conversation, when its public id is missing or not its own.
const HISTORY_ID: &str = "pythonHistoryId";
const HISTORY_IDENTITY: &str = "pythonHistoryIdentity";
const HISTORY_PROFILE: &str = "agent-framework-python.history-identity";

/// A saved message. `Debug` shows no text.
#[derive(Clone, Copy, PartialEq)]
pub struct StoredMessage<'a>(&'a JsonMap);

impl<'a> StoredMessage<'a> {
    pub(super) fn new(message: &'a JsonMap) -> Self {
        Self(message)
    }

    /// The saved JSON.
    #[must_use]
    pub fn json(self) -> &'a JsonMap {
        self.0
    }

    /// The message for the framework, with its public id.
    ///
    /// # Errors
    ///
    /// It has no form that this program can read.
    pub fn message(self) -> Result<Message> {
        message_to_core(self.0, Owner::Entry)
    }

    /// The id that the program or the model gave.
    #[must_use]
    pub fn message_id(self) -> Option<&'a str> {
        self.0.get("messageId")?.as_str()
    }

    /// The name of this one message in its conversation. It is the public id, or an own one when two messages have the same id.
    #[must_use]
    pub fn history_id(self) -> Option<&'a str> {
        let own = has_profile(self.0.get(HISTORY_IDENTITY), HISTORY_PROFILE);
        let own = self
            .0
            .get(HISTORY_ID)
            .filter(|_| own)
            .and_then(Value::as_str);
        own.or_else(|| self.message_id())
            .filter(|id| !id.is_empty())
    }

    /// A name of this version must be one. The name of another program is only for that program.
    pub(super) fn check_history_id(self) -> Result<()> {
        let is_ours = has_profile(self.0.get(HISTORY_IDENTITY), HISTORY_PROFILE);
        let id = self.0.get(HISTORY_ID).and_then(Value::as_str);
        if is_ours && id.is_none_or(|id| id.trim().is_empty()) {
            return Err(invalid("pythonHistoryId must be a non-empty string."));
        }
        Ok(())
    }

    /// The contents in the shared form.
    #[must_use]
    pub fn contents(self) -> &'a [Value] {
        let contents = self.0.get("contents").and_then(Value::as_array);
        contents.map_or(&[], Vec::as_slice)
    }

    pub(crate) fn is_system(self) -> bool {
        self.0.get("role").is_some_and(|role| role == "system")
    }

    /// The values of the program and the marks of compaction.
    pub(crate) fn property(self, name: &str) -> Option<&'a Value> {
        self.0.get("extensionData")?.get(name)
    }

    /// Compaction hid it from the model.
    #[must_use]
    pub fn is_excluded(self) -> bool {
        self.property("_excluded") == Some(&Value::Bool(true))
    }

    /// The group that compaction gave it.
    pub(crate) fn group(self) -> Option<&'a str> {
        self.property("_group")?.get("id")?.as_str()
    }
}

impl fmt::Debug for StoredMessage<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoredMessage")
            .field("contents", &self.contents().len())
            .finish_non_exhaustive()
    }
}
