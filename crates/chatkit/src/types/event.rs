//! Events for the browser.

use serde::{Deserialize, Serialize};

use super::open::open_enum;
use super::{Thread, ThreadItem};

open_enum! {
    /// What happened in a thread. The browser gets each one as `data: <JSON>` and an empty line.
    ThreadStreamEvent {
        /// A new thread.
        ThreadCreated(ThreadCreatedEvent) = "thread.created",
        /// A thread has a new title or another status.
        ThreadUpdated(ThreadUpdatedEvent) = "thread.updated",
        /// A new item, which can still grow.
        ItemAdded(ThreadItemAddedEvent) = "thread.item.added",
        /// An item has more.
        ItemUpdated(ThreadItemUpdatedEvent) = "thread.item.updated",
        /// An item is complete. The server saves it now.
        ItemDone(ThreadItemDoneEvent) = "thread.item.done",
        /// An item is gone.
        ItemRemoved(ThreadItemRemovedEvent) = "thread.item.removed",
        /// Another item is at the place of the one with the same id.
        ItemReplaced(ThreadItemReplacedEvent) = "thread.item.replaced",
        /// The work failed.
        Error(ErrorEvent) = "error",
    }
}

impl ThreadStreamEvent {
    /// The event for the browser, without the values that are only for the program. An event about a hidden item gives none.
    #[must_use]
    pub fn for_browser(self) -> Option<Self> {
        Some(match self {
            Self::ThreadCreated(event) => Self::ThreadCreated(ThreadCreatedEvent {
                thread: event.thread.for_browser(),
            }),
            Self::ThreadUpdated(event) => Self::ThreadUpdated(ThreadUpdatedEvent {
                thread: event.thread.for_browser(),
            }),
            Self::ItemAdded(event) => Self::ItemAdded(ThreadItemAddedEvent {
                item: event.item.for_browser()?,
            }),
            Self::ItemDone(event) => Self::ItemDone(ThreadItemDoneEvent {
                item: event.item.for_browser()?,
            }),
            Self::ItemReplaced(event) => Self::ItemReplaced(ThreadItemReplacedEvent {
                item: event.item.for_browser()?,
            }),
            other => other,
        })
    }
}

/// A new thread.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ThreadCreatedEvent {
    /// The thread.
    pub thread: Thread,
}

impl ThreadCreatedEvent {
    /// A new thread.
    #[must_use]
    pub fn new(thread: Thread) -> Self {
        Self { thread }
    }
}

/// A thread has a new title or another status.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ThreadUpdatedEvent {
    /// The thread as it is now.
    pub thread: Thread,
}

impl ThreadUpdatedEvent {
    /// A thread that changed.
    #[must_use]
    pub fn new(thread: Thread) -> Self {
        Self { thread }
    }
}

/// A new item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ThreadItemAddedEvent {
    /// The item.
    pub item: ThreadItem,
}

impl ThreadItemAddedEvent {
    /// A new item.
    #[must_use]
    pub fn new(item: ThreadItem) -> Self {
        Self { item }
    }
}

/// An item has more.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ThreadItemUpdatedEvent {
    /// The item.
    pub item_id: String,
    /// What is new.
    pub update: ThreadItemUpdate,
}

impl ThreadItemUpdatedEvent {
    /// An item has more.
    #[must_use]
    pub fn new(item_id: impl Into<String>, update: ThreadItemUpdate) -> Self {
        Self {
            item_id: item_id.into(),
            update,
        }
    }
}

/// An item is complete.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ThreadItemDoneEvent {
    /// The item.
    pub item: ThreadItem,
}

impl ThreadItemDoneEvent {
    /// A complete item.
    #[must_use]
    pub fn new(item: ThreadItem) -> Self {
        Self { item }
    }
}

/// An item is gone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ThreadItemRemovedEvent {
    /// The item.
    pub item_id: String,
}

impl ThreadItemRemovedEvent {
    /// An item that is gone.
    #[must_use]
    pub fn new(item_id: impl Into<String>) -> Self {
        Self {
            item_id: item_id.into(),
        }
    }
}

/// Another item is at the place of the one with the same id.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ThreadItemReplacedEvent {
    /// The new item.
    pub item: ThreadItem,
}

impl ThreadItemReplacedEvent {
    /// An item in place of the one with the same id.
    #[must_use]
    pub fn new(item: ThreadItem) -> Self {
        Self { item }
    }
}

/// The work failed. The person reads the message, so never put the text of an error into it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorEvent {
    /// `custom`, or a code for which `ChatKit` has a text, such as `stream.error`.
    #[serde(default = "custom")]
    pub code: String,
    /// The text for the person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// The person can try again.
    #[serde(default)]
    pub allow_retry: bool,
}

fn custom() -> String {
    "custom".to_owned()
}

impl Default for ErrorEvent {
    fn default() -> Self {
        Self {
            code: custom(),
            message: None,
            allow_retry: false,
        }
    }
}

open_enum! {
    /// What is new in an item.
    ThreadItemUpdate {
        /// The next piece of a text of the assistant.
        TextDelta(AssistantMessageTextDelta) = "assistant_message.content_part.text_delta",
    }
}

/// The next piece of a text of the assistant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct AssistantMessageTextDelta {
    /// The place of the text in the content of the message.
    pub content_index: usize,
    /// The new piece.
    pub delta: String,
}

impl AssistantMessageTextDelta {
    /// The next piece of the content at this place.
    #[must_use]
    pub fn new(content_index: usize, delta: impl Into<String>) -> Self {
        Self {
            content_index,
            delta: delta.into(),
        }
    }
}
