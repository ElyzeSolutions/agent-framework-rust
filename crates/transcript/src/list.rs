//! The messages of one model call.

use std::collections::BTreeSet;
use std::ops::Range;
use std::sync::Arc;

use agent_framework_types::Message;

use crate::{Entry, Marks, MessageKey, Origin};

/// The messages of one model call.
///
/// Middleware can add, replace and remove messages here. Each change counts for this call only. The list knows which message takes
/// the place of which one, so a summary that compaction makes later goes back to the run only when it covers messages of the run.
#[derive(Debug, Clone, Default)]
pub struct MessageList {
    entries: Vec<Entry>,
    changes: Vec<Change>,
}

/// A decision of compaction that goes back to the run.
#[derive(Debug, Clone)]
pub enum Change {
    /// The marks of a message are different now.
    Marks {
        /// The message.
        key: MessageKey,
        /// Its new marks.
        marks: Marks,
    },
    /// A summary takes the place of messages of the run.
    Summary {
        /// The first message that it covers. The summary goes before it.
        before: MessageKey,
        /// The summary.
        message: Arc<Message>,
        /// Its marks.
        marks: Marks,
    },
}

impl MessageList {
    pub(crate) fn from_entries(entries: Vec<Entry>) -> Self {
        Self {
            entries,
            changes: Vec::new(),
        }
    }

    /// All entries, also the ones that the model does not see.
    #[must_use]
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// All entries, to change them. For compaction: middleware uses the other methods.
    pub fn entries_mut(&mut self) -> &mut Vec<Entry> {
        &mut self.entries
    }

    /// Gives all entries away.
    #[must_use]
    pub fn into_entries(self) -> Vec<Entry> {
        self.entries
    }

    /// The messages that the model sees, in order.
    pub fn visible(&self) -> impl Iterator<Item = &Message> {
        self.entries
            .iter()
            .filter(|entry| !entry.is_excluded())
            .map(|entry| entry.message.as_ref())
    }

    /// The number of entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True without any entry.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Adds a message at the end, for this call only.
    pub fn push(&mut self, message: impl Into<Arc<Message>>) {
        self.entries.push(Entry::new(message, Origin::ThisCall));
    }

    /// Adds a message before the entry at `index`, for this call only. A large `index` is the end.
    pub fn insert(&mut self, index: usize, message: impl Into<Arc<Message>>) {
        let entry = Entry::new(message, Origin::ThisCall);
        self.entries.insert(index.min(self.entries.len()), entry);
    }

    /// Replaces the message at `index`, for this call only. The new one stands for the old one.
    pub fn replace(&mut self, index: usize, message: impl Into<Arc<Message>>) {
        if let Some(entry) = self.entries.get_mut(index) {
            entry.stands_for.extend(entry.key.take());
            entry.origin = Origin::ThisCall;
            entry.message = message.into();
        }
    }

    /// Replaces the messages of a range with other ones, for this call only. Each new message stands for all old ones together.
    ///
    /// So a middleware can cut one message into two, or join two into one, and a summary that compaction makes of the new messages
    /// still goes back to the run. The new messages are hidden only when all old ones were.
    pub fn replace_range<M: Into<Arc<Message>>>(
        &mut self,
        range: Range<usize>,
        messages: impl IntoIterator<Item = M>,
    ) {
        let end = range.end.min(self.entries.len());
        let range = range.start.min(end)..end;
        let old = self.entries.get(range.clone()).unwrap_or_default();
        let keys = old
            .iter()
            .flat_map(|entry| entry.stands_for.iter().chain(&entry.key));
        let keys: BTreeSet<MessageKey> = keys.copied().collect();
        let hidden = old.first().filter(|_| old.iter().all(Entry::is_excluded));
        let reason = hidden.and_then(|entry| entry.marks.exclude_reason.clone());
        let is_hidden = hidden.is_some();
        let new = messages.into_iter().map(|message| {
            let mut entry = Entry::new(message, Origin::ThisCall);
            entry.stands_for.extend(&keys);
            if is_hidden {
                entry.marks.excluded = true;
                entry.marks.exclude_reason.clone_from(&reason);
            }
            entry
        });
        let new: Vec<Entry> = new.collect();
        self.entries.splice(range, new);
    }

    /// Changes the message at `index`, for this call only. The message of the run stays as it is.
    pub fn change(&mut self, index: usize, change: impl FnOnce(&mut Message)) {
        if let Some(entry) = self.entries.get_mut(index) {
            change(Arc::make_mut(&mut entry.message));
        }
    }

    /// Removes the entry at `index`, for this call only.
    pub fn remove(&mut self, index: usize) -> Option<Entry> {
        (index < self.entries.len()).then(|| self.entries.remove(index))
    }

    /// Removes all entries, for this call only.
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Writes down a decision of compaction for the run.
    pub fn record(&mut self, change: Change) {
        self.changes.push(change);
    }

    /// Takes the decisions of compaction since the last call.
    pub fn take_changes(&mut self) -> Vec<Change> {
        std::mem::take(&mut self.changes)
    }
}

impl<M: Into<Arc<Message>>> FromIterator<M> for MessageList {
    /// Messages of a program that calls a model without a run.
    fn from_iter<I: IntoIterator<Item = M>>(messages: I) -> Self {
        let entries = messages
            .into_iter()
            .map(|message| Entry::new(message, Origin::Input))
            .collect();
        Self::from_entries(entries)
    }
}

impl From<Vec<Message>> for MessageList {
    fn from(messages: Vec<Message>) -> Self {
        messages.into_iter().collect()
    }
}
