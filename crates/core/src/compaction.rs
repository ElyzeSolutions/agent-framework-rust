//! Makes the conversation smaller.

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use agent_framework_transcript::{MessageList, Tokenizer};
use agent_framework_types::{Message, Result, UsageDetails};
use serde::{Deserialize, Serialize};

use crate::{BoxFuture, ModelCallInfo, Tool};

/// What a strategy can know about the request besides its messages.
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct CompactionContext {
    /// The most tokens of a request, after the place for the answer is taken away. `None`: nobody set a limit.
    pub token_limit: Option<u64>,
    /// The tokens of the request that are not messages: instructions and tools.
    pub fixed_tokens: u64,
    /// The tokens of the model call before this one, as the service counted them.
    pub last_usage: Option<UsageDetails>,
    /// The place of the request in its run.
    pub call: ModelCallInfo,
    /// The counter of the run. It goes before the one of the strategy, because all numbers of one list must come from the same counter.
    pub tokenizer: Option<Arc<dyn Tokenizer>>,
}

impl fmt::Debug for CompactionContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CompactionContext")
            .field("token_limit", &self.token_limit)
            .field("fixed_tokens", &self.fixed_tokens)
            .field("last_usage", &self.last_usage)
            .field("call", &self.call)
            .field("has_tokenizer", &self.tokenizer.is_some())
            .finish()
    }
}

impl CompactionContext {
    /// The context of a request of this call. Nobody knows more about it yet.
    #[must_use]
    pub fn new(call: ModelCallInfo) -> Self {
        Self {
            call,
            ..Self::default()
        }
    }

    /// The counter of the run, or else this one.
    #[must_use]
    pub fn counter<'a>(&'a self, own: Option<&'a dyn Tokenizer>) -> Option<&'a dyn Tokenizer> {
        self.tokenizer.as_deref().or(own)
    }
}

/// A summary that was made from a copy of the messages, before a request needs it. A program can store it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct PreparedCompaction {
    /// The summary.
    pub summary: Message,
    /// The ids of the messages that it covers, in their order. An id that other messages have too makes the summary useless, see
    /// [`fits`](Self::fits).
    pub covers: Vec<String>,
}

impl PreparedCompaction {
    /// A summary of the messages with these ids.
    #[must_use]
    pub fn new(summary: Message, covers: Vec<String>) -> Self {
        Self { summary, covers }
    }

    /// True when the model still sees all covered messages of the list, in the same order. If not, the summary is of no use.
    ///
    /// It is also false when the list has one more message with a covered id, hidden or not, or had one. Nobody can say then which one
    /// the summary covers, and it could hide a later question.
    #[must_use]
    pub fn fits(&self, messages: &MessageList) -> bool {
        let mut covered: HashMap<&str, usize> = HashMap::new();
        for id in &self.covers {
            *covered.entry(id).or_default() += 1;
        }
        let entries = messages.entries().iter();
        let ids = entries.filter_map(|entry| entry.message.message_id.as_deref());
        for id in ids.chain(messages.removed_ids()) {
            if let Some(left) = covered.get_mut(id) {
                let Some(less) = left.checked_sub(1) else {
                    return false;
                };
                *left = less;
            }
        }
        let mut ids = self.covers.iter().peekable();
        for message in messages.visible() {
            ids.next_if(|id| message.message_id.as_ref() == Some(*id));
        }
        !self.covers.is_empty() && ids.peek().is_none()
    }
}

/// Makes a list of messages smaller. It hides messages and adds summaries; it deletes nothing.
///
/// It runs before each model call, after all middleware.
pub trait CompactionStrategy: Send + Sync {
    /// The name for logs.
    fn name(&self) -> &str;

    /// Changes the list. The answer is true when something changed.
    fn compact<'a>(&'a self, messages: &'a mut MessageList) -> BoxFuture<'a, Result<bool>>;

    /// The same as [`compact`](Self::compact) for a strategy that wants to know more about the request. The run calls this one.
    fn compact_with<'a>(
        &'a self,
        messages: &'a mut MessageList,
        context: &'a CompactionContext,
    ) -> BoxFuture<'a, Result<bool>> {
        let _ = context;
        self.compact(messages)
    }

    /// Makes a summary beside the run, so no request waits for it. It gets a copy of the messages. `None`: nothing to prepare.
    fn prepare<'a>(
        &'a self,
        messages: MessageList,
        context: &'a CompactionContext,
    ) -> BoxFuture<'a, Result<Option<PreparedCompaction>>> {
        let _ = (messages, context);
        Box::pin(std::future::ready(Ok(None)))
    }

    /// Uses a prepared summary in the next request. The answer is true when the list changed.
    ///
    /// When the summary does not [fit](PreparedCompaction::fits) any more, the list stays as it is, and the summary is thrown away.
    fn apply(&self, prepared: &PreparedCompaction, messages: &mut MessageList) -> bool {
        let _ = (prepared, messages);
        false
    }

    /// The counter of this strategy, when the caller has none.
    fn tokenizer(&self) -> Option<Arc<dyn Tokenizer>> {
        None
    }

    /// The strategy works only when the program keeps the history, not the service.
    fn requires_client_managed_history(&self) -> bool {
        false
    }

    /// A tool with which the model asks for this strategy.
    fn trigger_tool(&self) -> Option<Tool> {
        None
    }
}
