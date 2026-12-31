//! The parts of a live conversation.

use agent_framework_core::types::{Content, Raw, Role};

/// How sound becomes bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct AudioFormat {
    /// The media type, for example `audio/pcm`.
    pub media_type: String,
    /// How many samples a second has.
    pub sample_rate: u32,
}

impl AudioFormat {
    /// A format with this media type and this number of samples in a second.
    pub fn new(media_type: impl Into<String>, sample_rate: u32) -> Self {
        Self {
            media_type: media_type.into(),
            sample_rate,
        }
    }
}

/// One part of the conversation: a message, a call of a tool, or its result.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RealtimeItem {
    /// The id of the item.
    pub id: Option<String>,
    /// Who says it. A call and its result have none.
    pub role: Option<Role>,
    /// What it says.
    pub contents: Vec<Content>,
    /// What the provider gave.
    pub raw: Raw,
}

impl RealtimeItem {
    /// An item with these contents.
    #[must_use]
    pub fn new(contents: Vec<Content>) -> Self {
        Self {
            contents,
            ..Self::default()
        }
    }

    /// Sets the id.
    #[must_use]
    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// Sets who says it.
    #[must_use]
    pub fn with_role(mut self, role: Role) -> Self {
        self.role = Some(role);
        self
    }
}
