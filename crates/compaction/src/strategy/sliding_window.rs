//! Keeps the newest groups or turns.

use std::collections::HashSet;

use agent_framework_core::transcript::GroupKind;
use agent_framework_core::types::Result;

use super::{Pins, SharedTokenizer, group_strategy, invalid};
use crate::groups::{GroupRef, Groups};
use crate::reason;

/// Keeps the newest groups and hides all others.
///
/// One group is one message of a person, one text of the model, or one tool call with its results. With [`turns`](Self::turns) the
/// window is a number of turns: a turn starts with a message of a person.
#[derive(Clone)]
pub struct SlidingWindowStrategy {
    window: Window,
    keeps_system: bool,
    pub(super) pins: Pins,
    pub(super) tokenizer: Option<SharedTokenizer>,
}

#[derive(Clone, Copy)]
enum Window {
    Groups(usize),
    Turns(usize),
}

group_strategy!(SlidingWindowStrategy);

impl SlidingWindowStrategy {
    /// Keeps the newest groups. Instructions do not count.
    ///
    /// # Errors
    ///
    /// The number is 0.
    pub fn new(keep_last_groups: usize) -> Result<Self> {
        if keep_last_groups == 0 {
            return Err(invalid("keep_last_groups must be more than 0, got 0"));
        }
        Ok(Self::with(Window::Groups(keep_last_groups)))
    }

    /// Keeps the newest turns, and each older turn that waits for a result or a person.
    ///
    /// # Errors
    ///
    /// The number is 0.
    pub fn turns(keep_last_turns: usize) -> Result<Self> {
        if keep_last_turns == 0 {
            return Err(invalid("keep_last_turns must be more than 0, got 0"));
        }
        Ok(Self::with(Window::Turns(keep_last_turns)))
    }

    fn with(window: Window) -> Self {
        Self {
            window,
            keeps_system: true,
            pins: Pins::default(),
            tokenizer: None,
        }
    }

    /// Chooses whether instructions always stay. The default is yes.
    #[must_use]
    pub fn preserve_system(mut self, keeps: bool) -> Self {
        self.keeps_system = keeps;
        self
    }

    fn decide(&self, groups: &mut Groups<'_>) {
        let candidates: Vec<_> = groups
            .visible()
            .filter(|group| group.kind() != GroupKind::System)
            .collect();
        let kept: HashSet<usize> = match self.window {
            Window::Groups(count) => candidates
                .iter()
                .rev()
                .take(count)
                .map(GroupRef::index)
                .collect(),
            Window::Turns(count) => {
                let mut turns: Vec<_> = candidates.iter().map(GroupRef::turn).collect();
                turns.sort_unstable();
                turns.dedup();
                let mut kept: HashSet<_> = turns.into_iter().rev().take(count).collect();
                let open = candidates.iter().filter(|group| group.has_open_call());
                kept.extend(open.map(GroupRef::turn));
                let kept = candidates
                    .iter()
                    .filter(|group| kept.contains(&group.turn()));
                kept.map(GroupRef::index).collect()
            }
        };
        let hidden: Vec<_> = groups
            .visible()
            .filter(|group| !kept.contains(&group.index()))
            .filter(|group| !(self.keeps_system && group.kind() == GroupKind::System))
            .filter(|group| !self.pins.hold(group))
            .map(|group| group.index())
            .collect();
        for index in hidden {
            groups.exclude(index, reason::SLIDING_WINDOW);
        }
    }
}
