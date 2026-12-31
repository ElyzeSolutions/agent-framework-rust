//! A request that the app refuses.

use std::fmt;

use http::StatusCode;

/// A request over HTTP that cannot be read, or that is not valid.
///
/// The caller sees the text, so it has no value that somebody else wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestError {
    message: String,
    status: StatusCode,
}

impl RequestError {
    /// An error with the status 400.
    pub fn new(message: impl Into<String>) -> Self {
        Self::with_status(message, StatusCode::BAD_REQUEST)
    }

    /// An error with another status.
    pub fn with_status(message: impl Into<String>, status: StatusCode) -> Self {
        Self {
            message: message.into(),
            status,
        }
    }

    /// The text for the caller.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }

    /// The status of the answer.
    #[must_use]
    pub fn status(&self) -> StatusCode {
        self.status
    }
}

impl fmt::Display for RequestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for RequestError {}

impl From<RequestError> for agent_framework_core::types::Error {
    fn from(error: RequestError) -> Self {
        use agent_framework_core::types::ErrorKind;
        Self::new(ErrorKind::InvalidValue, error.message.clone()).with_source(error)
    }
}
