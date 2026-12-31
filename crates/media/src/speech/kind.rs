//! What an update of a stream with speech is about.

use std::borrow::Cow;
use std::fmt;

use serde::{Deserialize, Serialize};

/// What an update is about. A provider can have a kind that this version does not know.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SpeechUpdateKind(Cow<'static, str>);

impl SpeechUpdateKind {
    /// The work starts.
    pub const SESSION_OPEN: Self = Self(Cow::Borrowed("session_open"));
    /// Something went wrong, and the stream goes on.
    pub const ERROR: Self = Self(Cow::Borrowed("error"));
    /// A next part of the text or of the sound.
    pub const UPDATING: Self = Self(Cow::Borrowed("updating"));
    /// A complete text or sound. It does not come after its parts again, except when the service says so.
    pub const UPDATED: Self = Self(Cow::Borrowed("updated"));
    /// The work is done.
    pub const SESSION_CLOSE: Self = Self(Cow::Borrowed("session_close"));

    /// The name as it is in JSON.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Most updates of a stream are the next part.
impl Default for SpeechUpdateKind {
    fn default() -> Self {
        Self::UPDATING
    }
}

impl From<&'static str> for SpeechUpdateKind {
    fn from(name: &'static str) -> Self {
        Self(Cow::Borrowed(name))
    }
}

impl From<String> for SpeechUpdateKind {
    fn from(name: String) -> Self {
        Self(Cow::Owned(name))
    }
}

impl fmt::Display for SpeechUpdateKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
