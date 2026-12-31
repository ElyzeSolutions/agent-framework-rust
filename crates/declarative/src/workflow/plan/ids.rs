//! The ids of the nodes. They are the same for the same definition, so a checkpoint fits after a new start.

use std::collections::HashSet;

use crate::action::known_kind;
use crate::value::Value;
use crate::workflow::check::{id_of, kind_of, target_of};
use crate::workflow::definition::branches;

/// Gives ids to nodes without one.
pub(super) struct Ids<'a> {
    index: usize,
    /// The ids that the definition gives to nodes. A new id never takes one of them, also when it comes first.
    given: HashSet<&'a str>,
    made: HashSet<String>,
}

impl<'a> Ids<'a> {
    pub(super) fn new(actions: &'a [Value]) -> Self {
        let mut given = HashSet::new();
        let mut open: Vec<&'a Value> = actions.iter().collect();
        while let Some(action) = open.pop() {
            let Value::Record(fields) = action else {
                continue;
            };
            let kind = kind_of(fields);
            let is_node = match kind {
                "If" | "ConditionGroup" | "Foreach" => false,
                "GotoAction" => target_of(fields).is_some(),
                kind => known_kind(kind).is_some(),
            };
            given.extend(id_of(fields).filter(|_| is_node));
            for branch in branches(kind, fields) {
                open.extend(branch);
            }
        }
        Self {
            index: 0,
            given,
            made: HashSet::new(),
        }
    }

    /// The number of the next action.
    pub(super) fn next(&mut self) -> usize {
        let index = self.index;
        self.index = index.saturating_add(1);
        index
    }

    /// The wanted id, or the first one after it with `_2`, `_3` and so on that is free.
    pub(super) fn free(&mut self, wanted: &str) -> String {
        let is_free = |id: &String| !self.given.contains(id.as_str()) && !self.made.contains(id);
        let mut names = std::iter::once(wanted.to_owned())
            .chain((2_usize..).map(|number| format!("{wanted}_{number}")));
        let id = names.find(is_free).unwrap_or_else(|| wanted.to_owned());
        self.made.insert(id.clone());
        id
    }
}
