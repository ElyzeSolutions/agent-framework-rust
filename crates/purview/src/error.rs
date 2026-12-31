//! What can go wrong with Purview.

use agent_framework_core::types::{Error, ErrorKind};

/// Why Purview gave no decision. It is the [`detail`](Error::detail) of the error.
///
/// ```
/// use agent_framework_core::types::ErrorKind;
/// use agent_framework_purview::PurviewFailure;
///
/// let error = PurviewFailure::Authentication.error("The token is old.");
/// assert_eq!(error.kind(), ErrorKind::IntegrationInvalidAuth);
/// assert_eq!(PurviewFailure::of(&error), Some(PurviewFailure::Authentication));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PurviewFailure {
    /// The service refused the token, or the person has no right.
    Authentication,
    /// The tenant has no license or no billing for Purview.
    PaymentRequired,
    /// Too many requests.
    RateLimit,
    /// The request did not work for another reason, or something for the request is missing.
    Request,
    /// The service gave an answer that nobody can read.
    Service,
    /// Work in the background cannot start.
    Job,
    /// Too much work waits in the background.
    JobLimit,
}

impl PurviewFailure {
    /// Makes an error of this kind.
    pub fn error(self, message: impl Into<String>) -> Error {
        let kind = match self {
            Self::Authentication => ErrorKind::IntegrationInvalidAuth,
            Self::Service => ErrorKind::IntegrationInvalidResponse,
            _ => ErrorKind::Integration,
        };
        Error::new(kind, message).with_detail(self)
    }

    /// The reason in an error, when Purview is the cause.
    #[must_use]
    pub fn of(error: &Error) -> Option<Self> {
        error.detail::<Self>().copied()
    }
}
