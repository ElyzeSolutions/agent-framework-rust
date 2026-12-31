//! The state of an older program version.

use std::fmt;

use agent_framework_core::types::{AgentResponse, JsonMap, Result};
use serde_json::{Value, json};

use super::check::check_state;
use super::entry::{Entry, EntryKind, entries};

/// A state of version 1. It can be read and never written. `Debug` shows no text.
#[derive(Clone, PartialEq)]
pub struct LegacyState(JsonMap);

impl LegacyState {
    pub(super) fn from_json(state: JsonMap) -> Result<Self> {
        // Version 1 saved a count that nobody measured as null. The shared rules do not allow it, and a reader needs no count.
        let mut checked = state.clone();
        remove_empty_counts(&mut checked);
        check_state(&checked)?;
        Ok(Self(state))
    }

    /// The version of the saved JSON.
    #[must_use]
    pub fn schema_version(&self) -> &str {
        let version = self.0.get("schemaVersion").and_then(Value::as_str);
        version.unwrap_or_default()
    }

    /// The saved JSON.
    #[must_use]
    pub fn json(&self) -> &JsonMap {
        &self.0
    }

    /// The conversation, from the oldest entry to the newest one.
    pub fn entries(&self) -> impl DoubleEndedIterator<Item = Entry<'_>> {
        entries(&self.0)
    }

    /// How many entries the conversation has.
    #[must_use]
    pub fn message_count(&self) -> usize {
        self.entries().count()
    }

    /// The answer of a turn. Version 1 has no other proof than the conversation.
    ///
    /// # Errors
    ///
    /// This program cannot read the answer.
    pub fn response(&self, correlation_id: &str) -> Result<Option<AgentResponse>> {
        let entry = self.entries().find(|entry| {
            let is_answer = matches!(entry.kind(), EntryKind::Response | EntryKind::Error);
            is_answer && entry.correlation_id() == Some(correlation_id)
        });
        entry.map(|entry| entry.response()).transpose()
    }
}

impl fmt::Debug for LegacyState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LegacyState")
            .field("schema_version", &self.schema_version())
            .field("entries", &self.message_count())
            .finish_non_exhaustive()
    }
}

fn remove_empty_counts(state: &mut JsonMap) {
    let clean = |usage: Option<&mut Value>| {
        if let Some(usage) = usage.and_then(Value::as_object_mut) {
            usage.retain(|key, value| !(key.ends_with("TokenCount") && value.is_null()));
        }
    };
    let history = state
        .get_mut("data")
        .and_then(|data| data.get_mut("conversationHistory"));
    for entry in history.and_then(Value::as_array_mut).into_iter().flatten() {
        clean(entry.get_mut("usage"));
        let messages = entry.get_mut("messages").and_then(Value::as_array_mut);
        for message in messages.into_iter().flatten() {
            let contents = message.get_mut("contents").and_then(Value::as_array_mut);
            for content in contents.into_iter().flatten() {
                if content.get("$type") == Some(&json!("usage")) {
                    clean(content.get_mut("usage"));
                }
            }
        }
    }
}
