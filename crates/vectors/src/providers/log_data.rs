//! What a log can say about a person.

use std::borrow::Cow;
use std::fmt;
use std::sync::Arc;

/// If a log can have the id of a person and the texts of messages.
#[derive(Clone, Default)]
#[non_exhaustive]
pub enum LogData {
    /// No: the log has `<redacted>` in their place.
    #[default]
    Hidden,
    /// Yes, as they are.
    Shown,
    /// The log has what this function makes of them.
    Masked(Arc<dyn Fn(&str) -> String + Send + Sync>),
}

impl LogData {
    /// The log has what this function makes of a value.
    pub fn masked(mask: impl Fn(&str) -> String + Send + Sync + 'static) -> Self {
        Self::Masked(Arc::new(mask))
    }

    pub(super) fn show<'a>(&self, value: &'a str) -> Cow<'a, str> {
        match self {
            Self::Hidden => Cow::Borrowed("<redacted>"),
            Self::Shown => Cow::Borrowed(value),
            Self::Masked(mask) => Cow::Owned(mask(value)),
        }
    }
}

impl fmt::Debug for LogData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Hidden => "Hidden",
            Self::Shown => "Shown",
            Self::Masked(_) => "Masked",
        })
    }
}
