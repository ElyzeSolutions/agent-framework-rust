//! A strategy of a program.

use agent_framework_core::transcript::{MessageList, Tokenizer};
use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, CompactionContext, CompactionStrategy};

use super::{SharedTokenizer, run};
use crate::groups::Groups;

/// A strategy that is a function over the groups of a list. [`from_groups`] makes it.
pub struct GroupStrategy<F> {
    name: String,
    rule: F,
    tokenizer: Option<SharedTokenizer>,
}

/// Makes a strategy of a function. The function hides groups or puts summaries in their place.
///
/// ```
/// use agent_framework_compaction::from_groups;
/// use agent_framework_core::Compaction;
///
/// // Only the last two turns stay.
/// let strategy = from_groups("last_turns", |groups| {
///     let last = groups.iter().map(|group| group.turn()).max().unwrap_or_default();
///     let old: Vec<_> = groups.visible().filter(|group| group.turn() + 2 <= last).map(|group| group.index()).collect();
///     for index in old {
///         groups.exclude(index, "old_turn");
///     }
/// });
/// let compaction = Compaction::new(strategy);
/// ```
pub fn from_groups<F>(name: impl Into<String>, rule: F) -> GroupStrategy<F>
where
    F: Fn(&mut Groups<'_>) + Send + Sync,
{
    GroupStrategy {
        name: name.into(),
        rule,
        tokenizer: None,
    }
}

impl<F: Fn(&mut Groups<'_>) + Send + Sync> GroupStrategy<F> {
    /// Counts the tokens of all messages before the function runs.
    #[must_use]
    pub fn with_tokenizer(mut self, tokenizer: std::sync::Arc<dyn Tokenizer>) -> Self {
        self.tokenizer = Some(tokenizer);
        self
    }

    /// Runs the strategy at once. It only computes, so a program without async code can use it.
    pub fn compact_now(&self, messages: &mut MessageList) -> bool {
        run(messages, self.tokenizer.as_deref(), &self.rule)
    }
}

impl<F: Fn(&mut Groups<'_>) + Send + Sync> CompactionStrategy for GroupStrategy<F> {
    fn name(&self) -> &str {
        &self.name
    }

    fn compact<'a>(&'a self, messages: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move { Ok(self.compact_now(messages)) })
    }

    fn compact_with<'a>(
        &'a self,
        messages: &'a mut MessageList,
        context: &'a CompactionContext,
    ) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            let counter = context.counter(self.tokenizer.as_deref());
            Ok(run(messages, counter, &self.rule))
        })
    }

    fn tokenizer(&self) -> Option<SharedTokenizer> {
        self.tokenizer.clone()
    }
}
