//! Conditions over a conversation: when a strategy starts, and when it has done enough.

use std::fmt;
use std::sync::Arc;

use crate::groups::Groups;

/// A condition over the groups of a list. Only what the model sees counts.
///
/// ```
/// use agent_framework_compaction::{ToolResultCompactionStrategy, Trigger};
///
/// // Above 20 000 tokens, old results of tools become short, until 10 000 tokens are left.
/// let strategy = ToolResultCompactionStrategy::new(2)
///     .when(Trigger::all([Trigger::tokens_exceed(20_000), Trigger::has_tool_calls()]))
///     .until(Trigger::tokens_below(10_000));
/// ```
#[derive(Clone)]
pub struct Trigger(Arc<dyn Fn(&Groups<'_>) -> bool + Send + Sync>);

impl Trigger {
    /// A condition of a program.
    pub fn new(rule: impl Fn(&Groups<'_>) -> bool + Send + Sync + 'static) -> Self {
        Self(Arc::new(rule))
    }

    /// Always true.
    #[must_use]
    pub fn always() -> Self {
        Self::new(|_| true)
    }

    /// Never true. As a target it says: hide all that can go.
    #[must_use]
    pub fn never() -> Self {
        Self::new(|_| false)
    }

    /// True with more tokens than this. Without a tokenizer, the tokens are an estimate.
    #[must_use]
    pub fn tokens_exceed(tokens: u64) -> Self {
        Self::new(move |groups| groups.visible_tokens() > tokens)
    }

    /// True with fewer tokens than this. Without a tokenizer, the tokens are an estimate.
    #[must_use]
    pub fn tokens_below(tokens: u64) -> Self {
        Self::new(move |groups| groups.visible_tokens() < tokens)
    }

    /// True with more messages than this. Instructions count too.
    #[must_use]
    pub fn messages_exceed(messages: usize) -> Self {
        Self::new(move |groups| groups.visible_messages() > messages)
    }

    /// True with more turns than this. A turn starts with a message of a person.
    #[must_use]
    pub fn turns_exceed(turns: usize) -> Self {
        Self::new(move |groups| groups.visible_turns() > turns)
    }

    /// True with more groups than this. Instructions count too.
    #[must_use]
    pub fn groups_exceed(number: usize) -> Self {
        Self::new(move |groups| groups.visible_groups() > number)
    }

    /// True when the model sees a call of a tool.
    #[must_use]
    pub fn has_tool_calls() -> Self {
        Self::new(|groups| groups.visible_tool_calls() > 0)
    }

    /// True when all conditions are true, and also without any condition.
    #[must_use]
    pub fn all(triggers: impl IntoIterator<Item = Self>) -> Self {
        let triggers: Vec<_> = triggers.into_iter().collect();
        Self::new(move |groups| triggers.iter().all(|trigger| trigger.fires(groups)))
    }

    /// True when one condition is true. Without any condition it is never true.
    #[must_use]
    pub fn any(triggers: impl IntoIterator<Item = Self>) -> Self {
        let triggers: Vec<_> = triggers.into_iter().collect();
        Self::new(move |groups| triggers.iter().any(|trigger| trigger.fires(groups)))
    }

    /// Asks the condition.
    #[must_use]
    pub fn fires(&self, groups: &Groups<'_>) -> bool {
        (self.0)(groups)
    }
}

impl fmt::Debug for Trigger {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Trigger").finish_non_exhaustive()
    }
}
