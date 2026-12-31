//! When a strategy of this crate starts, and when it has done enough.

use std::sync::Arc;

use agent_framework_core::transcript::CharacterEstimate;

use super::SharedTokenizer;
use crate::groups::Groups;
use crate::trigger::Trigger;

/// The conditions of a program. Without any, only the numbers of the strategy count.
#[derive(Clone, Default)]
pub(crate) struct Bounds {
    start: Option<Trigger>,
    stop: Option<Trigger>,
}

impl Bounds {
    pub(super) fn start(&mut self, trigger: Trigger) {
        self.start = Some(trigger);
    }

    pub(super) fn stop(&mut self, target: Trigger) {
        self.stop = Some(target);
    }

    pub(super) fn is_due(&self, groups: &Groups<'_>) -> bool {
        self.start
            .as_ref()
            .is_none_or(|trigger| trigger.fires(groups))
    }

    /// Without a target, the opposite of the start is the target.
    pub(super) fn is_done(&self, groups: &Groups<'_>) -> bool {
        match (&self.stop, &self.start) {
            (Some(target), _) => target.fires(groups),
            (None, Some(trigger)) => !trigger.fires(groups),
            (None, None) => false,
        }
    }

    /// A condition can ask for tokens, so there must be a count.
    pub(super) fn counter(&self, own: Option<&SharedTokenizer>) -> Option<SharedTokenizer> {
        let estimate = || -> Option<SharedTokenizer> {
            let has_condition = self.start.is_some() || self.stop.is_some();
            has_condition.then(|| Arc::new(CharacterEstimate) as SharedTokenizer)
        };
        own.cloned().or_else(estimate)
    }
}

/// Gives conditions to a strategy that has `bounds` and a `tokenizer`.
macro_rules! bounded {
    ($strategy:ident) => {
        impl $strategy {
            /// Starts only when the condition is true. Without [`until`](Self::until), the strategy then stops as soon as the
            /// condition is not true any more.
            #[must_use]
            pub fn when(mut self, trigger: $crate::Trigger) -> Self {
                self.bounds.start(trigger);
                self
            }

            /// Goes step by step from the oldest groups, and stops as soon as the condition is true.
            #[must_use]
            pub fn until(mut self, target: $crate::Trigger) -> Self {
                self.bounds.stop(target);
                self
            }

            fn counter(&self) -> Option<$crate::strategy::SharedTokenizer> {
                self.bounds.counter(self.tokenizer.as_ref())
            }
        }
    };
}
pub(super) use bounded;
