//! Ids for messages that have none. Links between a summary and its sources need them.

use std::collections::HashSet;
use std::sync::Arc;

use agent_framework_core::transcript::{Change, MessageList};

/// Gives each message without an id the id `msg_{place}`. An id that exists never changes.
///
/// The run learns the new ids, so a later model call finds the same messages under the same ids.
pub(crate) fn ensure_ids(list: &mut MessageList) {
    let is_missing = |id: Option<&str>| id.is_none_or(str::is_empty);
    let has_all = |list: &MessageList| {
        let mut entries = list.entries().iter();
        entries.all(|entry| !is_missing(entry.message.message_id.as_deref()))
    };
    if has_all(list) {
        return;
    }
    let known = list.entries().iter();
    let mut taken: HashSet<String> = known
        .filter_map(|entry| entry.message.message_id.clone())
        .collect();
    let mut next = list.len();
    let mut changes = Vec::new();
    for (place, entry) in list.entries_mut().iter_mut().enumerate() {
        if !is_missing(entry.message.message_id.as_deref()) {
            continue;
        }
        let mut id = format!("msg_{place}");
        while !taken.insert(id.clone()) {
            id = format!("msg_{next}");
            next += 1;
        }
        Arc::make_mut(&mut entry.message).message_id = Some(id);
        // The run must not learn a text that is for this call only.
        if let Some(key) = entry.key().filter(|_| !entry.is_changed()) {
            let message = Arc::clone(&entry.message);
            changes.push(Change::Message { key, message });
        }
    }
    for change in changes {
        list.record(change);
    }
}

/// The first of `id`, `id_2`, `id_3` ... that nobody has.
pub(crate) fn free_id(id: String, is_taken: impl Fn(&str) -> bool) -> String {
    if !is_taken(&id) {
        return id;
    }
    let mut number = 2_u64;
    loop {
        let other = format!("{id}_{number}");
        if !is_taken(&other) {
            return other;
        }
        number += 1;
    }
}
