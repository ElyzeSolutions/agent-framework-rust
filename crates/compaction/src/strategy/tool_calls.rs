//! Hides old tool calls.

use std::sync::Arc;

use agent_framework_core::transcript::Tokenizer;

use super::{Bounds, Pins, SharedTokenizer, bounded, group_strategy, older_tool_groups};
use crate::groups::Groups;
use crate::reason;

/// Hides old calls with their results and leaves nothing in their place. All other messages stay.
#[derive(Clone)]
pub struct SelectiveToolCallCompactionStrategy {
    keep_last: usize,
    bounds: Bounds,
    pub(super) pins: Pins,
    pub(super) tokenizer: Option<SharedTokenizer>,
}

group_strategy!(SelectiveToolCallCompactionStrategy);
bounded!(SelectiveToolCallCompactionStrategy);

impl SelectiveToolCallCompactionStrategy {
    /// Keeps the newest groups of tool calls. With 0 no call stays.
    #[must_use]
    pub fn new(keep_last_tool_call_groups: usize) -> Self {
        Self {
            keep_last: keep_last_tool_call_groups,
            bounds: Bounds::default(),
            pins: Pins::default(),
            tokenizer: None,
        }
    }

    /// Sets the counter for the conditions of [`when`](Self::when) and [`until`](Self::until). The default is an estimate.
    #[must_use]
    pub fn with_tokenizer(mut self, tokenizer: Arc<dyn Tokenizer>) -> Self {
        self.tokenizer = Some(tokenizer);
        self
    }

    fn decide(&self, groups: &mut Groups<'_>) {
        if !self.bounds.is_due(groups) {
            return;
        }
        for index in older_tool_groups(groups, self.keep_last, &self.pins) {
            if self.bounds.is_done(groups) {
                return;
            }
            groups.exclude(index, reason::TOOL_CALL);
        }
    }
}

impl Default for SelectiveToolCallCompactionStrategy {
    fn default() -> Self {
        Self::new(1)
    }
}
