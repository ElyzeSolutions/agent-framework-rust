use std::error::Error;
use std::fmt;
use std::sync::Arc;

/// Why there is no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TransportErrorKind {
    /// The request did not reach the service. Nothing ran there.
    Connect,
    /// The connection broke after the request was sent. The service can have done the work.
    Interrupted,
    /// A time limit ended.
    TimedOut,
    /// The transport has no free place for this request.
    Busy,
    /// The transport got no credential.
    Credential,
    /// Your program stopped the request, for example because the caller lost a right. The source is the error of your program.
    Refused,
    /// The body is longer than the client accepts.
    TooLong,
    /// Another failure.
    Other,
}

/// There is no answer of the service, or its body ended too early.
///
/// The message never holds a body, a header or an address with a query.
#[derive(Clone)]
pub struct TransportError {
    kind: TransportErrorKind,
    message: Arc<str>,
    source: Option<Arc<dyn Error + Send + Sync>>,
}

impl TransportError {
    /// Makes an error. Do not write data of a person into the message.
    pub fn new(kind: TransportErrorKind, message: impl Into<Arc<str>>) -> Self {
        Self {
            kind,
            message: message.into(),
            source: None,
        }
    }

    /// Your program stopped the request. The caller of the run can find `reason` again in the chain of causes.
    pub fn refused(reason: impl Into<Box<dyn Error + Send + Sync>>) -> Self {
        Self::new(
            TransportErrorKind::Refused,
            "the program stopped the request",
        )
        .with_source(reason)
    }

    pub(crate) fn too_long(limit: usize) -> Self {
        let message = format!("the answer is longer than {limit} bytes");
        Self::new(TransportErrorKind::TooLong, message)
    }

    /// Adds the cause.
    #[must_use]
    pub fn with_source(mut self, source: impl Into<Box<dyn Error + Send + Sync>>) -> Self {
        self.source = Some(Arc::from(source.into()));
        self
    }

    /// Why there is no answer.
    #[must_use]
    pub fn kind(&self) -> TransportErrorKind {
        self.kind
    }
}

impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl fmt::Debug for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TransportError")
            .field("kind", &self.kind)
            .field("message", &self.message)
            .finish_non_exhaustive()
    }
}

impl Error for TransportError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        let source = self.source.as_ref()?;
        Some(source.as_ref())
    }
}
