//! Makes cut groups whole, before a strategy reads them and before the model does.
//!
//! The strategies of this crate never cut a group. But the marks of a stored history can come from another program, a strategy of a
//! program can hide one message alone, and middleware can change a call for one model call.

use std::collections::{HashMap, HashSet};

use agent_framework_core::transcript::{Entry, MessageList, Tokenizer};

use crate::annotate::{annotate, annotate_from};
use crate::links::Links;
use crate::reconcile::undo;
use crate::spans::pieces;

/// Annotates the list and makes each group whole: when the model sees one message of it, it sees all of them.
pub(crate) fn annotate_whole(list: &mut MessageList, tokenizer: Option<&dyn Tokenizer>) {
    annotate(list, tokenizer);
    if has_cut_group(list.entries()) {
        annotate_from(list, 0, tokenizer);
    }
    show_pinned(list.entries_mut());
    show_parts(list.entries_mut());
}

/// True when messages that belong together have marks with different groups.
///
/// Only that is wrong. A program can put more messages into one group than the rules do.
fn has_cut_group(entries: &[Entry]) -> bool {
    let messages: Vec<_> = entries.iter().map(|entry| entry.message.as_ref()).collect();
    let pieces = pieces(&messages, &Links::of(&messages), 0);
    let mut ids: HashMap<usize, Option<&str>> = HashMap::new();
    pieces.iter().any(|piece| {
        let members = entries.get(piece.first..piece.end).unwrap_or_default();
        let mut members = members.iter().map(group_id);
        members.any(|id| *ids.entry(piece.root).or_insert(id) != id)
    })
}

/// Shows each pinned message and its group, also when a strategy does not know pins.
pub(crate) fn show_pinned(entries: &mut [Entry]) {
    show_groups(entries, |entry| entry.marks.pinned);
}

/// Shows the hidden messages of a group that the model sees in part.
fn show_parts(entries: &mut [Entry]) {
    if entries.iter().any(Entry::is_excluded) {
        show_groups(entries, |entry| !entry.is_excluded());
    }
}

/// Shows each group with a message for which the rule is true.
fn show_groups(entries: &mut [Entry], rule: impl Fn(&Entry) -> bool) {
    let needed: HashSet<String> = entries
        .iter()
        .filter(|entry| rule(entry))
        .filter_map(|entry| group_id(entry).map(str::to_owned))
        .collect();
    for entry in entries.iter_mut().filter(|entry| entry.is_excluded()) {
        if rule(entry) || group_id(entry).is_some_and(|id| needed.contains(id)) {
            undo(&mut entry.marks, None);
        }
    }
}

fn group_id(entry: &Entry) -> Option<&str> {
    entry.marks.group.as_ref().map(|group| group.id.as_str())
}
