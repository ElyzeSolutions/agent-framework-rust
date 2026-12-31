//! The history in the session.

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::{JsonMap, Message, Result};
use agent_framework_core::{BoxFuture, HistoryStore, Session, keys, stored_json};
use serde::{Deserialize, Serialize};

use super::is_excluded;
use super::overlap::{new_messages, new_messages_of_visible};

/// The Python version proves with it that the history has all messages of a conversation at the service. After a save of this version
/// the proof is old.
const COVERAGE: &str = "_agent_framework_service_history_coverage";

/// Keeps the messages in the state of the session. An agent uses it when it has no other history.
///
/// The object has no messages in itself, so one object serves all sessions. Save the session to keep them, for example with a
/// [`SessionStore`](crate::SessionStore).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionHistory {
    id: String,
    skip_excluded: bool,
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    #[serde(default)]
    messages: Vec<Message>,
    #[serde(flatten)]
    unknown: JsonMap,
}

impl SessionHistory {
    /// The history with the usual key, `in_memory`.
    #[must_use]
    pub fn new() -> Self {
        Self::with_id(keys::HISTORY)
    }

    /// A history with its own key in the state, for a second one in the same agent.
    pub fn with_id(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            skip_excluded: false,
        }
    }

    /// Does not load messages that compaction took out. They stay in the session.
    #[must_use]
    pub fn skip_excluded(mut self) -> Self {
        self.skip_excluded = true;
        self
    }

    fn add(&self, session: &Session, messages: &[Message]) -> Result<()> {
        if messages.is_empty() {
            return Ok(());
        }
        session.update(&self.id, |saved: &mut Saved| {
            let new = if self.skip_excluded {
                new_messages_of_visible(&saved.messages, messages)
            } else {
                new_messages(&saved.messages, messages)
            };
            // A program saves the session as JSON, and there one message could make all of it unreadable.
            for message in new {
                stored_json(message)?;
            }
            saved.messages.extend_from_slice(new);
            saved.unknown.remove(COVERAGE);
            Ok(())
        })?
    }
}

impl Default for SessionHistory {
    fn default() -> Self {
        Self::new()
    }
}

impl HistoryStore for SessionHistory {
    fn id(&self) -> &str {
        &self.id
    }

    fn is_in_session(&self) -> bool {
        true
    }

    fn load<'a>(&'a self, session: &'a Session) -> BoxFuture<'a, Result<Vec<Message>>> {
        mark_feature_used(features::IN_MEMORY_HISTORY_PROVIDER);
        let loaded = session.read(&self.id, |saved: Option<&Saved>| {
            let messages = saved.iter().flat_map(|saved| &saved.messages);
            let is_hidden = |message: &&Message| self.skip_excluded && is_excluded(message);
            messages
                .filter(|message| !is_hidden(message))
                .cloned()
                .collect()
        });
        Box::pin(std::future::ready(loaded))
    }

    fn save<'a>(
        &'a self,
        session: &'a Session,
        messages: &'a [Message],
    ) -> BoxFuture<'a, Result<()>> {
        mark_feature_used(features::IN_MEMORY_HISTORY_PROVIDER);
        Box::pin(std::future::ready(self.add(session, messages)))
    }
}
