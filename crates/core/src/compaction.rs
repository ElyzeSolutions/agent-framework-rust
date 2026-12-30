//! Makes the conversation smaller.

use std::sync::Arc;

use agent_framework_transcript::{MessageList, Tokenizer};
use agent_framework_types::Result;

use crate::{BoxFuture, Tool};

/// Makes a list of messages smaller. It hides messages and adds summaries; it deletes nothing.
///
/// It runs before each model call, after all middleware.
pub trait CompactionStrategy: Send + Sync {
    /// The name for logs.
    fn name(&self) -> &str;

    /// Changes the list. The answer is true when something changed.
    fn compact<'a>(&'a self, messages: &'a mut MessageList) -> BoxFuture<'a, Result<bool>>;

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
