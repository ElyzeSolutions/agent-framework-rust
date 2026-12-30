//! The messages of one run.

use std::sync::Arc;

use agent_framework_types::Message;

use crate::{Change, Entry, MessageKey, MessageList, Origin};

/// All messages that a run knows, in order.
///
/// Compaction marks messages and adds summaries. It deletes nothing.
#[derive(Debug, Clone, Default)]
pub struct Transcript {
    entries: Vec<Entry>,
    next: u64,
}

impl Transcript {
    /// No messages.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a message at the end and gives its identity.
    pub fn push(&mut self, message: impl Into<Arc<Message>>, origin: Origin) -> MessageKey {
        let mut entry = Entry::new(message, origin);
        let key = self.new_key();
        entry.key = Some(key);
        self.entries.push(entry);
        key
    }

    /// Takes the messages of a caller. Each one gets an identity in this run.
    pub fn extend(&mut self, list: MessageList) {
        for mut entry in list.into_entries() {
            entry.key = Some(self.new_key());
            entry.stands_for.clear();
            self.entries.push(entry);
        }
    }

    fn new_key(&mut self) -> MessageKey {
        let key = MessageKey(self.next);
        self.next += 1;
        key
    }

    /// Forgets all messages. The loop does it when the service keeps the conversation.
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// All entries, in order.
    #[must_use]
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// All entries, to change them before the first model call.
    pub fn entries_mut(&mut self) -> &mut Vec<Entry> {
        &mut self.entries
    }

    /// The list for one model call. A change of it does not change the run.
    #[must_use]
    pub fn for_call(&self) -> MessageList {
        MessageList::from_entries(self.entries.clone())
    }

    /// Takes over what compaction decided in one model call.
    pub fn apply(&mut self, changes: Vec<Change>) {
        for change in changes {
            match change {
                Change::Marks { key, marks } => {
                    if let Some(entry) = self.entry_mut(key) {
                        entry.marks = marks;
                    }
                }
                Change::Summary {
                    before,
                    message,
                    marks,
                } => {
                    let place = self
                        .entries
                        .iter()
                        .position(|entry| entry.key == Some(before));
                    let mut entry = Entry::new(message, Origin::Run);
                    entry.key = Some(self.new_key());
                    entry.marks = marks;
                    self.entries
                        .insert(place.unwrap_or(self.entries.len()), entry);
                }
            }
        }
    }

    fn entry_mut(&mut self, key: MessageKey) -> Option<&mut Entry> {
        self.entries.iter_mut().find(|entry| entry.key == Some(key))
    }
}
