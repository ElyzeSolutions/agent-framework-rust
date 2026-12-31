//! What goes wrong between this crate and the service.

use std::error::Error as StdError;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, ServiceFacts};
use agent_framework_transport::{TransportError, TransportErrorKind};

/// What went wrong, for code that must decide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CosmosErrorKind {
    /// The database, the container or the document does not exist.
    NotFound,
    /// A document with this id exists already.
    Conflict,
    /// The document has another `ETag`: somebody changed it.
    Changed,
    /// The request is larger than the service accepts.
    TooLarge,
    /// The service has no capacity for the request now. It did nothing.
    Busy,
    /// The service refused the credential, or there is none.
    Refused,
    /// The request has a mistake.
    Invalid,
    /// The part of the container that the request names has moved. The service did nothing.
    Moved,
    /// The request did not reach the service. It did nothing.
    Unreachable,
    /// There is no clear answer. The service did the work, or it did not.
    Unclear,
    /// Another failure.
    Other,
}

/// The service did not do what it was asked.
///
/// The text has no data of a person. What the service wrote is in [`service_message`](Self::service_message).
#[derive(Clone)]
pub struct CosmosError(Box<Inner>);

#[derive(Clone)]
struct Inner {
    kind: CosmosErrorKind,
    message: String,
    status: Option<u16>,
    sub_status: Option<u32>,
    operation: Option<usize>,
    retry_after: Option<Duration>,
    service_message: Option<String>,
    source: Option<Arc<dyn StdError + Send + Sync>>,
}

impl CosmosError {
    /// Makes an error. Do not write data of a person into the message.
    pub fn new(kind: CosmosErrorKind, message: impl Into<String>) -> Self {
        Self(Box::new(Inner {
            kind,
            message: message.into(),
            status: None,
            sub_status: None,
            operation: None,
            retry_after: None,
            service_message: None,
            source: None,
        }))
    }

    /// The error for a status of the service.
    #[must_use]
    pub fn of_status(status: u16, sub_status: Option<u32>) -> Self {
        let kind = match (status, sub_status) {
            // The copy of the data that answered is older than what this client wrote.
            (404, Some(1002)) | (408 | 500 | 502 | 503 | 504, _) => CosmosErrorKind::Unclear,
            (404, _) => CosmosErrorKind::NotFound,
            (409, _) => CosmosErrorKind::Conflict,
            (412, _) => CosmosErrorKind::Changed,
            (413, _) => CosmosErrorKind::TooLarge,
            (429 | 449, _) => CosmosErrorKind::Busy,
            (401 | 403, _) => CosmosErrorKind::Refused,
            (400, _) => CosmosErrorKind::Invalid,
            (410, _) => CosmosErrorKind::Moved,
            _ => CosmosErrorKind::Other,
        };
        let detail = sub_status.map_or_else(String::new, |sub| format!("/{sub}"));
        let message = format!("Azure Cosmos DB answered with the status {status}{detail}.");
        let mut error = Self::new(kind, message);
        error.0.status = Some(status);
        error.0.sub_status = sub_status;
        error
    }

    pub(crate) fn of_transport(error: TransportError) -> Self {
        let (kind, text) = match error.kind() {
            TransportErrorKind::Connect => (
                CosmosErrorKind::Unreachable,
                "Azure Cosmos DB is not reachable.",
            ),
            TransportErrorKind::Busy => (
                CosmosErrorKind::Busy,
                "The transport has no free place for the request.",
            ),
            TransportErrorKind::Interrupted | TransportErrorKind::TimedOut => (
                CosmosErrorKind::Unclear,
                "The answer of Azure Cosmos DB did not arrive.",
            ),
            TransportErrorKind::Credential => (
                CosmosErrorKind::Refused,
                "There is no credential for Azure Cosmos DB.",
            ),
            _ => (
                CosmosErrorKind::Other,
                "The request to Azure Cosmos DB failed.",
            ),
        };
        Self::new(kind, text).with_source(error)
    }

    /// Adds the cause.
    #[must_use]
    pub fn with_source(mut self, source: impl Into<Box<dyn StdError + Send + Sync>>) -> Self {
        self.0.source = Some(Arc::from(source.into()));
        self
    }

    /// Adds the number of the operation in its batch, from 0.
    #[must_use]
    pub fn with_operation(mut self, operation: usize) -> Self {
        self.0.operation = Some(operation);
        self
    }

    /// Adds how long the service wants the caller to wait.
    #[must_use]
    pub fn with_retry_after(mut self, wait: Option<Duration>) -> Self {
        self.0.retry_after = wait;
        self
    }

    /// Adds what the service wrote.
    #[must_use]
    pub fn with_service_message(mut self, message: Option<String>) -> Self {
        self.0.service_message = message;
        self
    }

    /// What went wrong.
    #[must_use]
    pub fn kind(&self) -> CosmosErrorKind {
        self.0.kind
    }

    /// The HTTP status, when the service answered.
    #[must_use]
    pub fn status(&self) -> Option<u16> {
        self.0.status
    }

    /// The operation of the batch that failed, from 0.
    #[must_use]
    pub fn operation(&self) -> Option<usize> {
        self.0.operation
    }

    /// How long the service wants the caller to wait.
    #[must_use]
    pub fn retry_after(&self) -> Option<Duration> {
        self.0.retry_after
    }

    /// What the service wrote. It can hold ids of your data.
    #[must_use]
    pub fn service_message(&self) -> Option<&str> {
        self.0.service_message.as_deref()
    }
}

impl fmt::Display for CosmosError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.message)
    }
}

impl fmt::Debug for CosmosError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CosmosError")
            .field("kind", &self.0.kind)
            .field("message", &self.0.message)
            .field("operation", &self.0.operation)
            .field("source", &self.0.source)
            .finish_non_exhaustive()
    }
}

impl StdError for CosmosError {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        let source = self.0.source.as_ref()?;
        Some(source.as_ref())
    }
}

/// The caller of a store sees the error of the framework. [`Error::downcast_ref`] finds this one in it.
impl From<CosmosError> for Error {
    fn from(error: CosmosError) -> Self {
        let code = error.0.sub_status.map(|code| code.to_string());
        let facts = ServiceFacts::new(error.status()).with_code(code.as_deref());
        Self::new(ErrorKind::Storage, error.to_string())
            .with_detail(facts)
            .with_source(error)
    }
}
