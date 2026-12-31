//! Runs a strategy on the list of one model call, or on a stored history.

use agent_framework_core::transcript::{Entry, MessageList};
use agent_framework_core::types::Result;
use agent_framework_core::{Compaction, CompactionContext, CompactionStrategy};

use crate::annotate::visible_tokens;
use crate::scope::Scope;
use crate::whole::annotate_whole;

/// When compaction runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Phase {
    /// Before a model call.
    InRun,
    /// Before a run, on the loaded context.
    BeforeRun,
    /// After a run, on the stored history.
    AfterRun,
}

impl Phase {
    /// The name for logs.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InRun => "in_run",
            Self::BeforeRun => "before_run",
            Self::AfterRun => "after_run",
        }
    }
}

/// What a strategy did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Outcome {
    /// The strategy changed something.
    pub changed: bool,
    /// The visible messages before.
    pub messages_before: usize,
    /// The visible messages after.
    pub messages_after: usize,
    /// The visible tokens before. Without a tokenizer nobody counts.
    pub tokens_before: Option<u64>,
    /// The visible tokens after.
    pub tokens_after: Option<u64>,
}

/// Runs the strategy on a list. After it, the model sees [`MessageList::visible`], and [`MessageList::take_changes`] has the
/// decisions for the run.
///
/// Without a strategy, a tokenizer still counts the messages.
///
/// # Errors
///
/// The error of the strategy, unchanged. The list is then as it was before.
pub async fn apply_compaction(
    list: &mut MessageList,
    compaction: &Compaction,
    phase: Phase,
) -> Result<Outcome> {
    apply_compaction_with(list, compaction, phase, &CompactionContext::default()).await
}

/// The same as [`apply_compaction`], and the strategy knows more about the request, for example its limit of tokens.
///
/// # Errors
///
/// The error of the strategy, unchanged. The list is then as it was before.
pub async fn apply_compaction_with(
    list: &mut MessageList,
    compaction: &Compaction,
    phase: Phase,
    context: &CompactionContext,
) -> Result<Outcome> {
    let strategy = compaction.strategy.as_ref();
    let own = || strategy.and_then(CompactionStrategy::tokenizer);
    let tokenizer = compaction.tokenizer.clone().or_else(own);
    let tokenizer = tokenizer.as_deref();
    let mut scope = Scope::open(list);
    let has_hidden = scope.list().entries().iter().any(Entry::is_excluded);
    if strategy.is_some() || tokenizer.is_some() || has_hidden {
        annotate_whole(scope.list(), tokenizer);
    }
    let size = |list: &MessageList| {
        (
            list.visible().count(),
            tokenizer.map(|_| visible_tokens(list)),
        )
    };
    let (messages_before, tokens_before) = size(scope.list());
    let mut changed = false;
    if let Some(strategy) = strategy {
        let mut context = context.clone();
        context.tokenizer = context.tokenizer.or_else(|| compaction.tokenizer.clone());
        changed = strategy.compact_with(scope.list(), &context).await?;
        // Also when it says that nothing changed: the numbers must be those of the request.
        annotate_whole(scope.list(), tokenizer);
    }
    let (messages_after, tokens_after) = size(scope.list());
    scope.close();
    let rejected = list.take_refused();
    if changed && let Some(strategy) = strategy {
        tracing::info!(
            compaction_phase = phase.as_str(),
            compaction_strategy = strategy.name(),
            compaction_included_messages_before = messages_before,
            compaction_included_messages_after = messages_after,
            compaction_included_tokens_before = tokens_before,
            compaction_included_tokens_after = tokens_after,
            "Compaction applied"
        );
    }
    if rejected > 0 {
        tracing::warn!(
            compaction_rejected_summary_count = rejected,
            "Rejected {rejected} compaction summary message(s) because their dependencies were not fully rooted in caller-owned \
             messages or registered middleware replacements."
        );
    }
    Ok(Outcome {
        changed,
        messages_before,
        messages_after,
        tokens_before,
        tokens_after,
    })
}
