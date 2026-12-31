//! Ids for messages that have none. Links between a summary and its sources need them.

use std::collections::{HashMap, HashSet};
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
        .chain(list.removed_ids().map(str::to_owned))
        .collect();
    let mut next = list.len();
    let (mut changes, mut made_up) = (Vec::new(), Vec::new());
    for (place, entry) in list.entries_mut().iter_mut().enumerate() {
        if !is_missing(entry.message.message_id.as_deref()) {
            continue;
        }
        let mut id = format!("msg_{place}");
        while !taken.insert(id.clone()) {
            id = format!("msg_{next}");
            next += 1;
        }
        Arc::make_mut(&mut entry.message).message_id = Some(id.clone());
        made_up.push(id);
        // The run must not learn a text that is for this call only.
        if let Some(key) = entry.key().filter(|_| !entry.is_changed()) {
            let message = Arc::clone(&entry.message);
            changes.push(Change::Message { key, message });
        }
    }
    for id in made_up {
        list.add_made_up_id(id);
    }
    for change in changes {
        list.record(change);
    }
}

/// The ids that are in use.
#[derive(Debug, Default)]
pub(crate) struct TakenIds {
    ids: HashSet<String>,
    /// For each id that came two times the next number to try. Without it, many equal ids take far too long.
    next: HashMap<String, u64>,
}

impl TakenIds {
    /// Takes the first of `id`, `id_2`, `id_3` ... that nobody has.
    pub(crate) fn take(&mut self, id: String) -> String {
        if self.ids.insert(id.clone()) {
            return id;
        }
        let next = self.next.entry(id.clone()).or_insert(2);
        loop {
            let other = format!("{id}_{next}");
            *next += 1;
            if self.ids.insert(other.clone()) {
                return other;
            }
        }
    }
}

impl FromIterator<String> for TakenIds {
    fn from_iter<I: IntoIterator<Item = String>>(ids: I) -> Self {
        Self {
            ids: ids.into_iter().collect(),
            next: HashMap::new(),
        }
    }
}
