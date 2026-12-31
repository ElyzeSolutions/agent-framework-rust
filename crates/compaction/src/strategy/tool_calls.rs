//! Hides old tool calls.

use super::{Pins, SharedTokenizer, group_strategy, older_tool_groups};
use crate::groups::Groups;
use crate::reason;

/// Hides old calls with their results and leaves nothing in their place. All other messages stay.
#[derive(Clone)]
pub struct SelectiveToolCallCompactionStrategy {
    keep_last: usize,
    pub(super) pins: Pins,
    pub(super) tokenizer: Option<SharedTokenizer>,
}

group_strategy!(SelectiveToolCallCompactionStrategy);

impl SelectiveToolCallCompactionStrategy {
    /// Keeps the newest groups of tool calls. With 0 no call stays.
    #[must_use]
    pub fn new(keep_last_tool_call_groups: usize) -> Self {
        Self {
            keep_last: keep_last_tool_call_groups,
            pins: Pins::default(),
            tokenizer: None,
        }
    }

    fn decide(&self, groups: &mut Groups<'_>) {
        for index in older_tool_groups(groups, self.keep_last, &self.pins) {
            groups.exclude(index, reason::TOOL_CALL);
        }
    }
}

impl Default for SelectiveToolCallCompactionStrategy {
    fn default() -> Self {
        Self::new(1)
    }
}
