//! The messages of a conversation.

use std::sync::Arc;

use agent_framework_types::{Message, Result};

use super::ContextProvider;
use crate::{BoxFuture, Session};

/// Keeps the messages of conversations.
pub trait HistoryStore: Send + Sync {
    /// The key of the store in an agent.
    fn id(&self) -> &str;

    /// All messages of a session, the oldest one first.
    fn load<'a>(&'a self, session: &'a Session) -> BoxFuture<'a, Result<Vec<Message>>>;

    /// Adds messages after the ones that the store has. It gets only new messages, all of one run or of one model call together.
    fn save<'a>(
        &'a self,
        session: &'a Session,
        messages: &'a [Message],
    ) -> BoxFuture<'a, Result<()>>;
}

/// A store and the rules for it. An agent can have several, for example one for the model and one for an audit.
#[derive(Clone)]
pub struct History {
    /// The store.
    pub store: Arc<dyn HistoryStore>,
    /// The model gets the history. `false` makes a store that is only written.
    pub load: bool,
    /// Saves the input of a run.
    pub save_input: bool,
    /// Saves the messages of a run.
    pub save_answers: bool,
    /// Saves messages of other providers too.
    pub save_context: SaveContext,
}

/// Which messages of other providers a history saves.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum SaveContext {
    /// None.
    #[default]
    No,
    /// The ones of all other providers.
    All,
    /// The ones of the providers with these ids.
    Of(Vec<String>),
}

impl History {
    /// Loads the history, and saves the input and the answers.
    pub fn new(store: impl HistoryStore + 'static) -> Self {
        Self {
            store: Arc::new(store),
            load: true,
            save_input: true,
            save_answers: true,
            save_context: SaveContext::No,
        }
    }

    /// Only saves. The model never sees this history.
    #[must_use]
    pub fn write_only(mut self) -> Self {
        self.load = false;
        self
    }
}

impl ContextProvider for History {
    fn id(&self) -> &str {
        self.store.id()
    }

    fn as_history(&self) -> Option<&History> {
        Some(self)
    }
}
