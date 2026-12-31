//! A conversation.

use agent_framework_core::types::JsonMap;
use serde::{Deserialize, Serialize};

use super::ThreadItem;

/// A conversation with a page of its items.
///
/// It does not say whose it is, because `ChatKit` does not know people. Keep the owner beside it, and read a thread only with both.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Thread {
    /// The id.
    pub id: String,
    /// The title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The time in ISO 8601.
    pub created_at: String,
    /// Whether the person can write.
    #[serde(default)]
    pub status: ThreadStatus,
    /// The hosts from which the browser loads images.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowed_image_domains: Option<Vec<String>>,
    /// Values of the program. The browser gets them.
    #[serde(default)]
    pub metadata: JsonMap,
    /// The items.
    pub items: Page<ThreadItem>,
}

impl Thread {
    /// An open thread without a title and without items.
    #[must_use]
    pub fn new(id: impl Into<String>, created_at: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            title: None,
            created_at: created_at.into(),
            status: ThreadStatus::Active,
            allowed_image_domains: None,
            metadata: JsonMap::new(),
            items: Page::default(),
        }
    }

    /// The thread for the browser, without hidden items and without the values that are only for the program.
    #[must_use]
    pub fn for_browser(mut self) -> Self {
        let items = self.items.data.into_iter();
        self.items.data = items.filter_map(ThreadItem::for_browser).collect();
        self
    }
}

/// Whether a person can write into a thread.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum ThreadStatus {
    /// Yes.
    #[default]
    Active,
    /// Not now.
    Locked(LockedStatus),
    /// No more.
    Closed(ClosedStatus),
}

/// Nobody can write into the thread now.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LockedStatus {
    /// The reason for the person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Nobody can write into the thread any more.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ClosedStatus {
    /// The reason for the person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// A part of a list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page<T> {
    /// The values.
    #[serde(default = "Vec::new")]
    pub data: Vec<T>,
    /// There are more.
    #[serde(default)]
    pub has_more: bool,
    /// The next page starts after this id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

impl<T> Default for Page<T> {
    fn default() -> Self {
        Self {
            data: Vec::new(),
            has_more: false,
            after: None,
        }
    }
}
