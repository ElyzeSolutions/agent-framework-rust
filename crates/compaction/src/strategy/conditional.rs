//! A strategy that runs only under a condition.

use std::sync::Arc;

use agent_framework_core::transcript::{CharacterEstimate, MessageList, Tokenizer};
use agent_framework_core::types::Result;
use agent_framework_core::{
    BoxFuture, CompactionContext, CompactionStrategy, PreparedCompaction, Tool,
};

use crate::groups::Groups;
use crate::scope::Scope;
use crate::trigger::Trigger;

/// Runs another strategy only when a condition is true. [`run_when`] makes it.
pub struct ConditionalStrategy<S> {
    trigger: Trigger,
    strategy: S,
}

/// Runs a strategy only when the condition is true.
///
/// It works with each strategy, also with one that asks a model for a summary. The strategies of this crate that need no model have
/// `when` and `until` of their own, and stop step by step.
pub fn run_when<S: CompactionStrategy>(trigger: Trigger, strategy: S) -> ConditionalStrategy<S> {
    ConditionalStrategy { trigger, strategy }
}

impl<S: CompactionStrategy> ConditionalStrategy<S> {
    fn fires(&self, list: &mut MessageList) -> bool {
        let tokenizer = self.strategy.tokenizer();
        let tokenizer = tokenizer.as_deref().unwrap_or(&CharacterEstimate);
        self.trigger.fires(&Groups::of(list, Some(tokenizer)))
    }
}

impl<S: CompactionStrategy> CompactionStrategy for ConditionalStrategy<S> {
    fn name(&self) -> &str {
        self.strategy.name()
    }

    fn compact<'a>(&'a self, messages: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            let mut scope = Scope::open(messages);
            let changed = self.fires(scope.list()) && self.strategy.compact(scope.list()).await?;
            scope.close();
            Ok(changed)
        })
    }

    fn compact_with<'a>(
        &'a self,
        messages: &'a mut MessageList,
        context: &'a CompactionContext,
    ) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            let mut scope = Scope::open(messages);
            let changed = self.fires(scope.list())
                && self.strategy.compact_with(scope.list(), context).await?;
            scope.close();
            Ok(changed)
        })
    }

    fn prepare<'a>(
        &'a self,
        mut messages: MessageList,
        context: &'a CompactionContext,
    ) -> BoxFuture<'a, Result<Option<PreparedCompaction>>> {
        Box::pin(async move {
            if self.fires(&mut messages) {
                self.strategy.prepare(messages, context).await
            } else {
                Ok(None)
            }
        })
    }

    fn apply(&self, prepared: &PreparedCompaction, messages: &mut MessageList) -> bool {
        self.strategy.apply(prepared, messages)
    }

    fn tokenizer(&self) -> Option<Arc<dyn Tokenizer>> {
        self.strategy.tokenizer()
    }

    fn requires_client_managed_history(&self) -> bool {
        self.strategy.requires_client_managed_history()
    }

    fn trigger_tool(&self) -> Option<Tool> {
        self.strategy.trigger_tool()
    }
}
