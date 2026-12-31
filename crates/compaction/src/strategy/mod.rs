//! The strategies.

mod bounds;
mod conditional;
mod context_window;
mod custom;
mod sliding_window;
mod summarization;
mod summary_input;
mod token_budget;
mod tool_calls;
mod tool_results;
mod triggered;
mod truncation;
mod unload_skills;

use std::sync::Arc;

use agent_framework_core::transcript::{GroupKind, MessageList, Tokenizer};
use agent_framework_core::types::{Error, ErrorKind, Result};

pub use conditional::{ConditionalStrategy, run_when};
pub use context_window::ContextWindowCompactionStrategy;
pub use custom::{GroupStrategy, from_groups};
pub use sliding_window::SlidingWindowStrategy;
pub use summarization::{DEFAULT_SUMMARIZATION_PROMPT, SummarizationStrategy};
pub use summary_input::{SummaryInput, select_summary_input};
pub use token_budget::TokenBudgetComposedStrategy;
pub use tool_calls::SelectiveToolCallCompactionStrategy;
pub use tool_results::ToolResultCompactionStrategy;
pub use triggered::{AgentTriggeredCompactionStrategy, CONSUMED_KEY};
pub use truncation::TruncationStrategy;
pub use unload_skills::{
    SKILL_CONTEXT_NAME_KEY, SKILL_UNLOAD_SELECTION_KEY, UnloadSkillsCompactionStrategy,
};

use bounds::{Bounds, bounded};

use crate::groups::{GroupRef, Groups};
use crate::scope::Scope;

/// A counter that several strategies share.
pub(crate) type SharedTokenizer = Arc<dyn Tokenizer>;

/// Groups that a program keeps with a rule. A group with a pinned message stays too.
#[derive(Clone, Default)]
pub(crate) struct Pins(Vec<Pin>);

type Pin = Arc<dyn Fn(&GroupRef<'_>) -> bool + Send + Sync>;

impl Pins {
    fn add(&mut self, pin: impl Fn(&GroupRef<'_>) -> bool + Send + Sync + 'static) {
        self.0.push(Arc::new(pin));
    }

    fn hold(&self, group: &GroupRef<'_>) -> bool {
        group.is_pinned() || self.0.iter().any(|pin| pin(group))
    }
}

/// Runs a rule on the groups of a list. A rule only computes, so it can run without async code.
fn run(
    list: &mut MessageList,
    tokenizer: Option<&dyn Tokenizer>,
    rule: impl FnOnce(&mut Groups<'_>),
) -> bool {
    let mut scope = Scope::open(list);
    let mut groups = Groups::of(scope.list(), tokenizer);
    rule(&mut groups);
    let changed = groups.finish();
    scope.close();
    changed
}

/// Makes a strategy of a type that decides about groups with `decide` and has `pins` and a `counter`.
macro_rules! group_strategy {
    ($strategy:ident $(, { $($more:item)* })?) => {
        impl $strategy {
            /// Keeps each group for which the rule is true.
            #[must_use]
            pub fn pin(
                mut self,
                rule: impl Fn(&$crate::GroupRef<'_>) -> bool + Send + Sync + 'static,
            ) -> Self {
                self.pins.add(rule);
                self
            }

            /// Runs the strategy at once. It only computes, so a program without async code can use it.
            pub fn compact_now(&self, messages: &mut agent_framework_core::transcript::MessageList) -> bool {
                $crate::strategy::run(messages, self.counter().as_deref(), |groups| self.decide(groups))
            }
        }

        impl agent_framework_core::CompactionStrategy for $strategy {
            fn name(&self) -> &str {
                stringify!($strategy)
            }

            fn compact<'a>(
                &'a self,
                messages: &'a mut agent_framework_core::transcript::MessageList,
            ) -> agent_framework_core::BoxFuture<'a, agent_framework_core::types::Result<bool>> {
                Box::pin(async move { Ok(self.compact_now(messages)) })
            }

            fn compact_with<'a>(
                &'a self,
                messages: &'a mut agent_framework_core::transcript::MessageList,
                context: &'a agent_framework_core::CompactionContext,
            ) -> agent_framework_core::BoxFuture<'a, agent_framework_core::types::Result<bool>> {
                Box::pin(async move {
                    let own = self.counter();
                    let counter = context.counter(own.as_deref());
                    Ok($crate::strategy::run(messages, counter, |groups| self.decide(groups)))
                })
            }

            fn tokenizer(&self) -> Option<std::sync::Arc<dyn agent_framework_core::transcript::Tokenizer>> {
                self.counter()
            }

            $($($more)*)?
        }
    };
}
use group_strategy;

/// The visible tool groups without the newest ones and without the pinned ones.
fn older_tool_groups(groups: &Groups<'_>, keep_last: usize, pins: &Pins) -> Vec<usize> {
    let tools: Vec<_> = groups
        .visible()
        .filter(|group| group.kind() == GroupKind::ToolCall)
        .collect();
    let older = tools.len().saturating_sub(keep_last);
    let older = tools
        .into_iter()
        .take(older)
        .filter(|group| !pins.hold(group));
    older.map(|group| group.index()).collect()
}

fn invalid(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidValue, message)
}

/// Checks a setting of a strategy.
fn require(is_valid: bool, message: &str) -> Result<()> {
    if is_valid {
        Ok(())
    } else {
        Err(invalid(message))
    }
}
