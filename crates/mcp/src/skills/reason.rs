//! Why a skill of a server is not there.

use std::fmt::Display;

use agent_framework_core::telemetry::Telemetry;

/// The log always has our own words. The words of the server follow only when the program allows private data.
pub(super) struct Reason {
    words: String,
    detail: Option<String>,
}

impl Reason {
    /// `words` must not have a text of the server.
    pub(super) fn new(words: impl Into<String>) -> Self {
        Self {
            words: words.into(),
            detail: None,
        }
    }

    /// Adds what the server wrote.
    pub(super) fn with(mut self, detail: impl Display) -> Self {
        self.detail = Some(detail.to_string());
        self
    }

    /// Says in which step it happened.
    pub(super) fn in_step(mut self, step: &str) -> Self {
        self.words = format!("{step}: {}", self.words);
        self
    }

    pub(super) fn log_text(&self, telemetry: &Telemetry) -> String {
        let words = &self.words;
        match &self.detail {
            None => words.clone(),
            Some(detail) => format!("{words} ({})", telemetry.log_private(detail)),
        }
    }
}

impl From<&'static str> for Reason {
    fn from(words: &'static str) -> Self {
        Self::new(words)
    }
}
