//! One run of a strategy: it ends with decisions for the run, or it leaves no trace.

use std::collections::{HashMap, HashSet};

use agent_framework_core::transcript::{Change, Entry, MessageList};

use crate::ids::ensure_ids;
use crate::reconcile::{decisions, undo};
use crate::whole::show_pinned;

/// Holds the list while a strategy works on it.
///
/// When the strategy fails, or when nobody waits for it any more, the list gets its old state back. Else a summary could be half done.
pub(crate) struct Scope<'a> {
    list: &'a mut MessageList,
    before: Vec<Entry>,
    earlier: Vec<Change>,
    refused: usize,
    is_open: bool,
}

impl<'a> Scope<'a> {
    pub(crate) fn open(list: &'a mut MessageList) -> Self {
        ensure_ids(list);
        let (earlier, refused) = (list.take_changes(), list.take_refused());
        let before = list.entries().to_vec();
        show_lost_sources(list.entries_mut());
        show_pinned(list.entries_mut());
        Self {
            list,
            before,
            earlier,
            refused,
            is_open: true,
        }
    }

    pub(crate) fn list(&mut self) -> &mut MessageList {
        self.list
    }

    /// Writes down the decisions for the run, and how many summaries the run cannot take.
    pub(crate) fn close(mut self) {
        self.is_open = false;
        ensure_ids(self.list);
        show_pinned(self.list.entries_mut());
        let recorded: HashSet<_> = self.earlier.iter().filter_map(summary_id).collect();
        let (decisions, rejected) = decisions(&self.before, self.list.entries(), &recorded);
        // Marks and summaries of a strategy inside of this one are in the new decisions already.
        let new_ids: HashSet<_> = decisions.iter().filter_map(summary_id).collect();
        let mut notes = HashMap::new();
        for change in self.list.take_changes() {
            if let Change::Message { key, message } = change {
                notes.insert(key, message);
            }
        }
        let earlier = std::mem::take(&mut self.earlier).into_iter();
        let earlier: Vec<_> = earlier
            .filter(|change| summary_id(change).is_none_or(|id| !new_ids.contains(id)))
            .collect();
        let mut notes: Vec<_> = notes.into_iter().collect();
        notes.sort_by_key(|(key, _)| *key);
        let notes = notes
            .into_iter()
            .map(|(key, message)| Change::Message { key, message });
        for change in earlier.into_iter().chain(notes).chain(decisions) {
            self.list.record(change);
        }
        // The new decisions have the ones of a strategy inside of this one.
        self.list.take_refused();
        self.list.refuse(self.refused + rejected);
    }
}

impl Drop for Scope<'_> {
    fn drop(&mut self) {
        if self.is_open {
            *self.list.entries_mut() = std::mem::take(&mut self.before);
            self.list.take_changes();
            for change in std::mem::take(&mut self.earlier) {
                self.list.record(change);
            }
            self.list.take_refused();
            self.list.refuse(self.refused);
        }
    }
}

fn summary_id(change: &Change) -> Option<&str> {
    match change {
        Change::Summary { message, .. } => message.message_id.as_deref(),
        _ => None,
    }
}

/// Shows messages again whose summary does not exist. Without this, their content is lost.
fn show_lost_sources(entries: &mut [Entry]) {
    // A message with another text can stand for the summary here. Then nobody can say that the summary is lost.
    if entries.iter().any(|entry| !entry.stands_for().is_empty()) {
        return;
    }
    let known: HashSet<String> = entries
        .iter()
        .filter_map(|entry| entry.message.message_id.clone())
        .collect();
    for entry in entries.iter_mut().filter(|entry| entry.is_excluded()) {
        let marks = &mut entry.marks;
        let summary = marks
            .group
            .as_ref()
            .and_then(|group| group.summarized_by.as_deref());
        let is_lost = match summary {
            Some(id) => !known.contains(id),
            None => marks.exclude_reason.as_deref() == Some(crate::reason::SUMMARIZED),
        };
        if is_lost {
            undo(marks, None);
        }
    }
}
