//! Errors that the caller may read, and errors that only the log gets.

use std::fmt;

use agent_framework_core::types::{Error, ErrorKind};

/// What a caller has to do after a refused request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum RefusalKind {
    /// The input has a mistake.
    Input,
    /// The input asks for something that this host cannot do.
    Turn,
    /// The input does not fit the saved state. The caller can read the state again and send another input.
    Continuation,
}

/// A mistake of the caller. A function that reads the input of a request returns it to say what is wrong.
///
/// The caller reads the text. So put no secret and nothing about the program into it. Each other error stays in the log, and the caller
/// gets a general text.
///
/// ```
/// use agent_framework_core::types::Result;
/// use agent_framework_foundry_hosting::InvalidHostedRequest;
///
/// fn read(input: &str) -> Result<&str> {
///     if input.is_empty() {
///         return Err(InvalidHostedRequest::new("Send at least one word.").into());
///     }
///     Ok(input)
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidHostedRequest {
    message: String,
    kind: RefusalKind,
}

impl InvalidHostedRequest {
    /// A mistake in the input.
    pub fn new(message: impl Into<String>) -> Self {
        Self::with_kind(RefusalKind::Input, message)
    }

    /// The input asks for something that this host cannot do.
    pub fn turn(message: impl Into<String>) -> Self {
        Self::with_kind(RefusalKind::Turn, message)
    }

    /// The input does not fit the saved state.
    pub fn continuation(message: impl Into<String>) -> Self {
        Self::with_kind(RefusalKind::Continuation, message)
    }

    fn with_kind(kind: RefusalKind, message: impl Into<String>) -> Self {
        let message = message.into();
        Self { message, kind }
    }

    /// The text for the caller.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }

    /// What the caller has to do.
    #[must_use]
    pub const fn kind(&self) -> RefusalKind {
        self.kind
    }

    /// Finds the mistake of the caller in an error. An error that only has such a mistake deeper in its causes is none: the program
    /// put another meaning around it.
    #[must_use]
    pub fn find(error: &Error) -> Option<&Self> {
        std::error::Error::source(error)?.downcast_ref()
    }
}

impl fmt::Display for InvalidHostedRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for InvalidHostedRequest {}

impl From<InvalidHostedRequest> for Error {
    fn from(refusal: InvalidHostedRequest) -> Self {
        Self::new(ErrorKind::AgentInvalidRequest, refusal.message.clone()).with_source(refusal)
    }
}

/// Another request changed the state after this one read it. Nothing of this one is saved.
///
/// A store of your own returns it from a save, and the hosts then answer with their own text for a conflict.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SessionConflict;

impl fmt::Display for SessionConflict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Another request advanced this agent session; reload before writing.")
    }
}

impl std::error::Error for SessionConflict {}

impl From<SessionConflict> for Error {
    fn from(conflict: SessionConflict) -> Self {
        Self::new(ErrorKind::Storage, conflict.to_string()).with_source(conflict)
    }
}

/// True when a save lost against a newer one, also when the store has its own error for it.
#[must_use]
pub fn is_session_conflict(error: &Error) -> bool {
    error.downcast_ref::<SessionConflict>().is_some()
        || error
            .downcast_ref::<crate::StoreError>()
            .is_some_and(crate::StoreError::is_conflict)
}
