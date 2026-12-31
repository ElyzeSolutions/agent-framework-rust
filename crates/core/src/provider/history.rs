//! The messages of a conversation.

use std::sync::Arc;

use agent_framework_transcript::Tokenizer;
use agent_framework_types::{Message, Result};
use serde::{Deserialize, Serialize};

use super::ContextProvider;
use crate::{BoxFuture, Session};

/// Keeps the messages of conversations.
///
/// What a store accepts it gives back, unchanged and in order. It refuses all messages of a save when it cannot keep one of them:
/// [`stored_json`](crate::stored_json) finds a message that nobody could read again. An empty id is the same as no id.
pub trait HistoryStore: Send + Sync {
    /// The key of the store in an agent.
    fn id(&self) -> &str;

    /// True when the messages are only in the session. A host that may keep nothing can use such a store, because it drops the session.
    fn is_in_session(&self) -> bool {
        false
    }

    /// All messages of a session, the oldest one first.
    fn load<'a>(&'a self, session: &'a Session) -> BoxFuture<'a, Result<Vec<Message>>>;

    /// The newest checkpoint of a session, and only the messages after it.
    ///
    /// Without its own version it gives all messages and no checkpoint. A store with its own version leaves out the oldest whole turns
    /// when the rest has more tokens than the budget. It also gives each message an id that stays the same at each load, because a
    /// checkpoint names a message.
    fn load_recent<'a>(
        &'a self,
        session: &'a Session,
        budget: Option<&'a HistoryBudget>,
    ) -> BoxFuture<'a, Result<LoadedHistory>> {
        let _ = budget;
        let messages = self.load(session);
        Box::pin(async move { Ok(LoadedHistory::new(messages.await?)) })
    }

    /// Keeps a checkpoint. The messages before it stay in the store. The answer is false when the store has no place for checkpoints.
    fn save_checkpoint<'a>(
        &'a self,
        session: &'a Session,
        checkpoint: &'a Checkpoint,
    ) -> BoxFuture<'a, Result<bool>> {
        let _ = (session, checkpoint);
        Box::pin(std::future::ready(Ok(false)))
    }

    /// Adds messages after the ones that the store has. It gets only new messages, all of one run or of one model call together.
    fn save<'a>(
        &'a self,
        session: &'a Session,
        messages: &'a [Message],
    ) -> BoxFuture<'a, Result<()>>;
}

/// Messages that take the place of the older part of a conversation, for example a summary and facts to keep.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Checkpoint {
    /// What the model sees in place of the older messages.
    pub messages: Vec<Message>,
    /// The id of the last message that the checkpoint covers.
    pub through: String,
}

impl Checkpoint {
    /// A checkpoint for all messages up to the one with this id.
    pub fn new(messages: Vec<Message>, through: impl Into<String>) -> Self {
        Self {
            messages,
            through: through.into(),
        }
    }
}

/// The most tokens that a history may have, and how to count them.
#[derive(Clone)]
#[non_exhaustive]
pub struct HistoryBudget {
    /// The most tokens, with the ones of the checkpoint.
    pub tokens: u64,
    /// The counter.
    pub tokenizer: Arc<dyn Tokenizer>,
}

impl HistoryBudget {
    /// A budget with this counter.
    pub fn new(tokens: u64, tokenizer: impl Tokenizer + 'static) -> Self {
        Self {
            tokens,
            tokenizer: Arc::new(tokenizer),
        }
    }
}

/// What a store loaded.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct LoadedHistory {
    /// The newest checkpoint.
    pub checkpoint: Option<Checkpoint>,
    /// The messages after the checkpoint, the oldest one first.
    pub messages: Vec<Message>,
    /// The budget was too small, so older messages that no checkpoint covers are missing. A program can tell it to the person.
    pub is_cut: bool,
}

impl LoadedHistory {
    /// All messages of a conversation, without a checkpoint.
    #[must_use]
    pub fn new(messages: Vec<Message>) -> Self {
        Self {
            messages,
            ..Self::default()
        }
    }
}

/// Switches the histories of one run off that load messages: nothing is loaded, and nothing is saved there. A history that is only
/// written stays. Put it into the values of the run: `agent.run("Hi").value(SkipHistories)`.
///
/// This is for a host that knows that the model service has the conversation. The model would get each message two times.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SkipHistories;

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
    /// Goes over the messages of the store before the model gets them. The store keeps all of them.
    pub filter_loaded: Option<MessageFilter>,
    /// Goes over the input before it is saved.
    pub filter_input: Option<MessageFilter>,
    /// Goes over the messages of a run before they are saved.
    pub filter_answers: Option<MessageFilter>,
}

/// Leaves messages out of a list, or changes them.
///
/// A call of a tool and its result belong together: most services refuse a conversation that has only one of them.
#[derive(Clone)]
pub struct MessageFilter(Arc<dyn Fn(Vec<Message>) -> Vec<Message> + Send + Sync>);

impl MessageFilter {
    /// A filter that gets the whole list and gives the new one.
    pub fn new(change: impl Fn(Vec<Message>) -> Vec<Message> + Send + Sync + 'static) -> Self {
        Self(Arc::new(change))
    }

    /// A filter that keeps the messages for which this is true.
    pub fn keep(is_kept: impl Fn(&Message) -> bool + Send + Sync + 'static) -> Self {
        Self::new(move |mut messages| {
            messages.retain(&is_kept);
            messages
        })
    }

    /// The messages after the filter. Without a filter, all of them.
    #[must_use]
    pub fn apply(filter: Option<&Self>, messages: Vec<Message>) -> Vec<Message> {
        match filter {
            Some(filter) => (filter.0)(messages),
            None => messages,
        }
    }
}

/// Which messages of other providers a history saves.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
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
            filter_loaded: None,
            filter_input: None,
            filter_answers: None,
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
