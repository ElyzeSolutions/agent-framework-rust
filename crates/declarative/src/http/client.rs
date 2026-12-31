//! What sends the bytes.

use agent_framework_core::BoxFuture;
use agent_framework_transport::{Body, TransportError};
use bytes::Bytes;
use http::{Request, Response};

/// Sends one prepared request. With the feature `http`, a `reqwest::Client` is one, with its own headers,
/// cookies, proxy and rules for a new address.
pub trait HttpClient: Send + Sync {
    /// Sends the request and returns when the head of the answer is there. The body follows as a stream. When the caller drops the
    /// future or the body, the request must stop.
    ///
    /// # Errors
    ///
    /// There is no answer. An answer with any status is no error.
    fn send(
        &self,
        request: Request<Bytes>,
    ) -> BoxFuture<'_, Result<Response<Body>, TransportError>>;
}
