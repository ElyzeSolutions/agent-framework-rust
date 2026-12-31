//! Why a service did not do what it was asked.

use std::error::Error as StdError;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_transport::{ServiceError, TransportError, TransportErrorKind};
use agent_framework_types::{Error, ErrorKind};

/// The service did not do what it was asked.
///
/// The text has no data of a person. When the service answered, the source is a [`ServiceError`] with the status, the headers and the
/// body. A program finds it in the [`Error`] of an operation with [`Error::downcast_ref`].
#[derive(Clone)]
pub struct CallError(Box<Inner>);

#[derive(Clone)]
struct Inner {
    kind: ErrorKind,
    message: String,
    answer: Option<ServiceError>,
    source: Option<Arc<dyn StdError + Send + Sync>>,
}

impl CallError {
    /// The text is the name of the service and what happened: `Qdrant did not delete the collection`.
    #[must_use]
    pub fn new(service: &str, what: &str) -> Self {
        Self(Box::new(Inner {
            kind: ErrorKind::Integration,
            message: format!("{service} {what}."),
            answer: None,
            source: None,
        }))
    }

    /// The service gave an answer that nobody can use: `The answer of Qdrant is not JSON.`
    #[must_use]
    pub fn invalid(service: &str, what: &str) -> Self {
        let mut error = Self::new(service, what);
        error.0.kind = ErrorKind::IntegrationInvalidResponse;
        error.0.message = format!("The answer of {service} {what}.");
        error
    }

    pub(super) fn of_answer(service: &str, answer: ServiceError) -> Self {
        let what = match answer.status {
            Some(status) => format!("answered with the status {}", status.as_u16()),
            None => "answered with an error".to_owned(),
        };
        let mut error = Self::new(service, &what);
        if matches!(answer.status.map(|status| status.as_u16()), Some(401 | 403)) {
            error.0.kind = ErrorKind::IntegrationInvalidAuth;
        }
        error.0.answer = Some(answer);
        error
    }

    pub(super) fn timed_out(service: &str) -> Self {
        let mut error = Self::new(service, "did not answer in time");
        error.0.kind = ErrorKind::TimedOut;
        error
    }

    fn no_credential(service: &str) -> Self {
        let mut error = Self::new(service, "got no credential");
        error.0.kind = ErrorKind::IntegrationInvalidAuth;
        error
    }

    pub(super) fn of_transport(service: &str, error: TransportError) -> Self {
        match error.kind() {
            TransportErrorKind::TimedOut => Self::timed_out(service),
            TransportErrorKind::Connect => Self::new(service, "is not reachable"),
            TransportErrorKind::Busy => Self::new(service, "has no free place for the request"),
            TransportErrorKind::Credential => Self::no_credential(service),
            TransportErrorKind::TooLong => Self::invalid(service, "is too long"),
            _ => Self::new(service, "gave no complete answer"),
        }
        .with_source(error)
    }

    /// Adds the cause.
    #[must_use]
    pub fn with_source(mut self, source: impl Into<Box<dyn StdError + Send + Sync>>) -> Self {
        self.0.source = Some(Arc::from(source.into()));
        self
    }

    /// The HTTP status, when the service answered.
    #[must_use]
    pub fn status(&self) -> Option<u16> {
        Some(self.0.answer.as_ref()?.status?.as_u16())
    }

    /// How long the service wants the caller to wait.
    #[must_use]
    pub fn retry_after(&self) -> Option<Duration> {
        self.0.answer.as_ref()?.retry_after()
    }
}

impl fmt::Display for CallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.message)
    }
}

impl fmt::Debug for CallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CallError")
            .field("message", &self.0.message)
            .field("status", &self.status())
            .field("source", &self.0.source)
            .finish_non_exhaustive()
    }
}

impl StdError for CallError {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        if let Some(answer) = &self.0.answer {
            return Some(answer);
        }
        let source = self.0.source.as_ref()?;
        Some(source.as_ref())
    }
}

impl From<CallError> for Error {
    fn from(error: CallError) -> Self {
        Self::new(error.0.kind, error.to_string()).with_source(error)
    }
}
