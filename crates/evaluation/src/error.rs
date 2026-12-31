//! The error of results that are not good enough.

use std::error::Error as StdError;
use std::fmt;

use agent_framework_core::types::Error;

/// The results of an evaluation are not good enough.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvalNotPassed(String);

impl EvalNotPassed {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }

    /// What is wrong, for a person.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for EvalNotPassed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl StdError for EvalNotPassed {}

/// So that `?` works beside other calls of the framework. [`Error::downcast_ref`] finds the original.
impl From<EvalNotPassed> for Error {
    fn from(error: EvalNotPassed) -> Self {
        Self::other(error)
    }
}
