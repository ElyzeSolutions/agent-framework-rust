//! What the visible groups of a list are, as numbers that each decision keeps up to date.
//!
//! A strategy can ask after each step if it has done enough. Without these numbers, each question reads the whole list again.

use std::collections::HashMap;

use agent_framework_core::transcript::GroupKind;

/// The visible groups, and the turns that have one.
#[derive(Default)]
pub(crate) struct Tally {
    pub(crate) groups: usize,
    pub(crate) tool_calls: usize,
    pub(crate) turns: usize,
    in_turn: HashMap<usize, usize>,
}

impl Tally {
    pub(crate) fn show(&mut self, kind: GroupKind, turn: usize) {
        self.groups += 1;
        self.tool_calls += usize::from(kind == GroupKind::ToolCall);
        if is_in_turn(kind, turn) {
            let groups = self.in_turn.entry(turn).or_default();
            self.turns += usize::from(*groups == 0);
            *groups += 1;
        }
    }

    pub(crate) fn hide(&mut self, kind: GroupKind, turn: usize) {
        self.groups = self.groups.saturating_sub(1);
        if kind == GroupKind::ToolCall {
            self.tool_calls = self.tool_calls.saturating_sub(1);
        }
        if is_in_turn(kind, turn)
            && let Some(groups) = self.in_turn.get_mut(&turn).filter(|groups| **groups > 0)
        {
            *groups -= 1;
            self.turns -= usize::from(*groups == 0);
        }
    }
}

/// Instructions are in no turn, and neither is what comes before the first message of a person.
pub(crate) fn is_in_turn(kind: GroupKind, turn: usize) -> bool {
    turn > 0 && kind != GroupKind::System
}

/// Counts turns. The marks of the messages decide. Without them, several messages of a person in a row are one turn.
#[derive(Default)]
pub(crate) struct Turns<'a> {
    turn: usize,
    last: usize,
    is_in_question: bool,
    known: HashMap<&'a str, usize>,
}

impl<'a> Turns<'a> {
    pub(crate) fn next(&mut self, kind: GroupKind, id: Option<&'a str>) -> usize {
        if let Some(id) = id {
            self.turn = *self.known.entry(id).or_insert_with(|| {
                self.last += 1;
                self.last
            });
        } else if kind == GroupKind::User && !self.is_in_question {
            self.last += 1;
            self.turn = self.last;
        }
        if kind != GroupKind::System {
            self.is_in_question = kind == GroupKind::User;
        }
        self.turn
    }
}
