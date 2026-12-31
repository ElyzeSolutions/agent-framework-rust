//! What the log shows of the data of people.

use std::fmt;
use std::sync::Arc;

/// What the log shows in the place of ids of people and of texts.
#[derive(Clone, Default)]
#[non_exhaustive]
pub enum LogText {
    /// `<redacted>`.
    #[default]
    Hidden,
    /// The data itself. Do not use it in production.
    Shown,
    /// What this function makes of it, for example a hash.
    Changed(Arc<dyn Fn(&str) -> String + Send + Sync>),
}

impl LogText {
    /// Shows what this function makes of the data.
    pub fn changed(change: impl Fn(&str) -> String + Send + Sync + 'static) -> Self {
        Self::Changed(Arc::new(change))
    }

    pub(crate) fn of(&self, data: &str) -> String {
        match self {
            Self::Hidden => "<redacted>".to_owned(),
            Self::Shown => data.to_owned(),
            Self::Changed(change) => change(data),
        }
    }
}

impl fmt::Debug for LogText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Hidden => "Hidden",
            Self::Shown => "Shown",
            Self::Changed(_) => "Changed",
        })
    }
}
