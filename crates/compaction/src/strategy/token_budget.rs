//! Runs strategies until the list fits.

use std::sync::Arc;

use agent_framework_core::transcript::{GroupKind, MessageList, Tokenizer};
use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, CompactionContext, CompactionStrategy, PreparedCompaction};

use super::{Pins, SharedTokenizer};
use crate::groups::{GroupRef, Groups};
use crate::reason;
use crate::scope::Scope;

/// Runs strategies one after the other until the list fits into a number of tokens.
///
/// When they are not enough, it hides the oldest groups, and at last instructions. The newest group always stays, so the list can
/// still be too large.
///
/// When the run knows the limit of the request, the messages and all other parts of the request together stay below that one too.
pub struct TokenBudgetComposedStrategy {
    budget: u64,
    strategies: Vec<Arc<dyn CompactionStrategy>>,
    stops_early: bool,
    pins: Pins,
    tokenizer: SharedTokenizer,
}

impl TokenBudgetComposedStrategy {
    /// Sets the tokens, the counter and the strategies in their order.
    pub fn new(
        token_budget: u64,
        tokenizer: Arc<dyn Tokenizer>,
        strategies: Vec<Arc<dyn CompactionStrategy>>,
    ) -> Self {
        Self {
            budget: token_budget,
            strategies,
            stops_early: true,
            pins: Pins::default(),
            tokenizer,
        }
    }

    /// Chooses whether the strategies stop when the list fits. The default is yes.
    #[must_use]
    pub fn early_stop(mut self, stops: bool) -> Self {
        self.stops_early = stops;
        self
    }

    /// Keeps each group for which the rule is true, when the strategies are not enough.
    #[must_use]
    pub fn pin(mut self, rule: impl Fn(&GroupRef<'_>) -> bool + Send + Sync + 'static) -> Self {
        self.pins.add(rule);
        self
    }

    fn groups<'a>(
        &'a self,
        list: &'a mut MessageList,
        context: &'a CompactionContext,
    ) -> Groups<'a> {
        Groups::of(list, context.counter(Some(self.tokenizer.as_ref())))
    }

    /// The tokens for the messages of this request.
    fn budget(&self, context: &CompactionContext) -> u64 {
        let room = |limit: u64| limit.saturating_sub(context.fixed_tokens);
        self.budget.min(context.token_limit.map_or(u64::MAX, room))
    }

    async fn run(&self, list: &mut MessageList, context: &CompactionContext) -> Result<bool> {
        let budget = self.budget(context);
        if self.groups(list, context).visible_tokens() <= budget {
            return Ok(false);
        }
        let mut changed = false;
        for strategy in &self.strategies {
            changed |= strategy.compact_with(list, context).await?;
            if self.stops_early && self.groups(list, context).visible_tokens() <= budget {
                return Ok(changed);
            }
        }
        let mut groups = self.groups(list, context);
        let last = groups.last_needed();
        let free: Vec<_> = groups
            .visible()
            .filter(|group| Some(group.index()) != last && !self.pins.hold(group))
            .map(|group| (group.index(), group.kind() == GroupKind::System))
            .collect();
        for (are_system, reason) in [
            (false, reason::TOKEN_BUDGET),
            (true, reason::TOKEN_BUDGET_STRICT),
        ] {
            for (index, _) in free
                .iter()
                .filter(|(_, is_system)| *is_system == are_system)
            {
                if groups.visible_tokens() <= budget {
                    break;
                }
                groups.exclude(*index, reason);
            }
        }
        Ok(groups.finish() || changed)
    }
}

impl CompactionStrategy for TokenBudgetComposedStrategy {
    fn name(&self) -> &'static str {
        "TokenBudgetComposedStrategy"
    }

    fn compact<'a>(&'a self, messages: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            self.compact_with(messages, &CompactionContext::default())
                .await
        })
    }

    fn compact_with<'a>(
        &'a self,
        messages: &'a mut MessageList,
        context: &'a CompactionContext,
    ) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            let mut scope = Scope::open(messages);
            let changed = self.run(scope.list(), context).await?;
            scope.close();
            Ok(changed)
        })
    }

    /// From half of the budget on, the first strategy that has a summary gives it.
    fn prepare<'a>(
        &'a self,
        mut messages: MessageList,
        context: &'a CompactionContext,
    ) -> BoxFuture<'a, Result<Option<PreparedCompaction>>> {
        Box::pin(async move {
            if self.groups(&mut messages, context).visible_tokens() <= self.budget(context) / 2 {
                return Ok(None);
            }
            for strategy in &self.strategies {
                let prepared = strategy.prepare(messages.clone(), context).await?;
                if prepared.is_some() {
                    return Ok(prepared);
                }
            }
            Ok(None)
        })
    }

    fn apply(&self, prepared: &PreparedCompaction, messages: &mut MessageList) -> bool {
        let mut strategies = self.strategies.iter();
        strategies.any(|strategy| strategy.apply(prepared, messages))
    }

    fn tokenizer(&self) -> Option<Arc<dyn Tokenizer>> {
        Some(Arc::clone(&self.tokenizer))
    }

    fn requires_client_managed_history(&self) -> bool {
        self.strategies
            .iter()
            .any(CompactionStrategy::requires_client_managed_history)
    }
}
