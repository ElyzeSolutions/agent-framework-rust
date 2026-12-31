//! Which messages stay when there are too many.

use std::collections::HashMap;

use agent_framework_compaction::{group_messages, open_approvals};
use agent_framework_types::Message;

/// The place of the first message that stays.
///
/// Messages that belong together stay or go together, for example a call and its result, also with others between them. So fewer
/// messages can stay than the limit, also none. A request that a person did not answer yet stays with everything after it, also when
/// these are more than the limit: the answer needs it.
pub(super) fn first_to_keep(messages: &[Message], limit: usize) -> usize {
    let count = messages.len();
    if count <= limit {
        return 0;
    }
    let mut bounds: HashMap<String, (usize, usize)> = HashMap::new();
    for span in group_messages(messages) {
        let (_, last) = bounds
            .entry(span.group_id)
            .or_insert((span.first, span.last));
        *last = span.last;
    }
    // How many groups begin at a place, and how many end before it.
    let mut begin = vec![0_usize; count + 1];
    let mut end = vec![0_usize; count + 1];
    for (first, last) in bounds.into_values() {
        add_one(&mut begin, first);
        add_one(&mut end, last + 1);
    }
    // A cut before this place goes through no group.
    let mut open_groups = 0;
    let mut free = Vec::with_capacity(count + 1);
    for (begin, end) in begin.into_iter().zip(end) {
        open_groups -= end;
        free.push(open_groups == 0);
        open_groups += begin;
    }
    let is_free = |place: &usize| free.get(*place).copied().unwrap_or(true);
    let mut first = count - limit;
    if let Some(open) = open_approvals(messages).first() {
        let before = (0..=*open).rev().find(is_free).unwrap_or_default();
        first = first.min(before);
    }
    (first..count).find(is_free).unwrap_or(count)
}

fn add_one(counts: &mut [usize], place: usize) {
    if let Some(count) = counts.get_mut(place) {
        *count += 1;
    }
}
