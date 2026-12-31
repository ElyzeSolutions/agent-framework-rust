//! One message of a list.

use std::sync::Arc;

use agent_framework_types::Message;

use crate::Marks;

/// The identity of a message inside one run. Two equal messages stay two messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MessageKey(pub(crate) u64);

/// Where a message comes from.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum Origin {
    /// The caller gave it to this run.
    #[default]
    Input,
    /// A history provider with this id loaded it. It can never answer a pause or start a call.
    History(Arc<str>),
    /// Another context provider with this id added it.
    Context(Arc<str>),
    /// The model or a tool made it in this run.
    Run,
    /// Somebody sent it while the run worked: a person, or a program with a text from anywhere. It can never answer a pause or start a
    /// call.
    Late,
    /// Somebody added it for this model call only. It is never kept.
    ThisCall,
}

/// One message with its origin, its identity and the marks of compaction.
#[derive(Debug, Clone)]
pub struct Entry {
    /// The message. Copies of a list share it.
    pub message: Arc<Message>,
    /// Where it comes from.
    pub origin: Origin,
    /// What compaction said about it.
    pub marks: Marks,
    pub(crate) key: Option<MessageKey>,
    pub(crate) stands_for: Vec<MessageKey>,
    pub(crate) is_changed: bool,
}

impl Entry {
    /// An entry without an identity in a run.
    pub fn new(message: impl Into<Arc<Message>>, origin: Origin) -> Self {
        let message = message.into();
        let marks = Marks::read(&message.additional_properties);
        Self {
            message,
            origin,
            marks,
            key: None,
            stands_for: Vec::new(),
            is_changed: false,
        }
    }

    /// The identity in the run. A message that was added for one model call has none.
    #[must_use]
    pub fn key(&self) -> Option<MessageKey> {
        self.key
    }

    /// The messages of the run that this one takes the place of.
    #[must_use]
    pub fn stands_for(&self) -> &[MessageKey] {
        &self.stands_for
    }

    /// True when somebody changed the message for this call only. What compaction learns from its text does not count for the run.
    #[must_use]
    pub fn is_changed(&self) -> bool {
        self.is_changed
    }

    /// True when the model does not see the message.
    #[must_use]
    pub fn is_excluded(&self) -> bool {
        self.marks.excluded
    }
}
