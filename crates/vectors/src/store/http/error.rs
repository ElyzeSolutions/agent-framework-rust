//! Why a service did not do what it was asked.

use std::error::Error as StdError;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_transport::{TransportError, TransportErrorKind};
use agent_framework_types::{Error, ErrorKind};

/// The service did not do what it was asked.
///
/// The text has no data of a person. What the service wrote is in [`service_message`](Self::service_message). A program finds this error
/// in the [`Error`] of an operation with [`Error::downcast_ref`].
#[derive(Clone)]
pub struct ServiceError(Box<Inner>);

#[derive(Clone)]
struct Inner {
    kind: ErrorKind,
    message: String,
    status: Option<u16>,
    retry_after: Option<Duration>,
    service_message: String,
    source: Option<Arc<dyn StdError + Send + Sync>>,
}

impl ServiceError {
    /// The text is the name of the service and what happened: `Qdrant did not delete the collection`.
    #[must_use]
    pub fn new(service: &str, what: &str) -> Self {
        Self(Box::new(Inner {
            kind: ErrorKind::Integration,
            message: format!("{service} {what}."),
            status: None,
            retry_after: None,
            service_message: String::new(),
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

    pub(super) fn of_status(service: &str, status: u16, service_message: String) -> Self {
        let mut error = Self::new(service, &format!("answered with the status {status}"));
        error.0.status = Some(status);
        error.0.service_message = service_message;
        error
    }

    pub(super) fn timed_out(service: &str) -> Self {
        let mut error = Self::new(service, "did not answer in time");
        error.0.kind = ErrorKind::TimedOut;
        error
    }

    pub(super) fn of_transport(service: &str, error: TransportError) -> Self {
        match error.kind() {
            TransportErrorKind::TimedOut => Self::timed_out(service),
            TransportErrorKind::Connect => Self::new(service, "is not reachable"),
            TransportErrorKind::Busy => Self::new(service, "has no free place for the request"),
            TransportErrorKind::Credential => Self::new(service, "got no credential"),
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

    pub(super) fn with_retry_after(mut self, wait: Option<Duration>) -> Self {
        self.0.retry_after = wait;
        self
    }

    /// The HTTP status, when the service answered.
    #[must_use]
    pub fn status(&self) -> Option<u16> {
        self.0.status
    }

    /// How long the service wants the caller to wait.
    #[must_use]
    pub fn retry_after(&self) -> Option<Duration> {
        self.0.retry_after
    }

    /// What the service wrote. It can hold data of your records.
    #[must_use]
    pub fn service_message(&self) -> &str {
        &self.0.service_message
    }
}

impl fmt::Display for ServiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.message)
    }
}

/// Without what the service wrote.
impl fmt::Debug for ServiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ServiceError")
            .field("message", &self.0.message)
            .field("source", &self.0.source)
            .finish_non_exhaustive()
    }
}

impl StdError for ServiceError {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        let source = self.0.source.as_ref()?;
        Some(source.as_ref())
    }
}

impl From<ServiceError> for Error {
    fn from(error: ServiceError) -> Self {
        Self::new(error.0.kind, error.to_string()).with_source(error)
    }
}
