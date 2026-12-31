//! What sends the bytes.

use agent_framework_core::BoxFuture;
use agent_framework_transport::{Body, TransportError, TransportErrorKind};
use bytes::Bytes;
use futures_util::StreamExt as _;
use http::{Request, Response};

/// Sends one prepared request. A `reqwest::Client` is one, with its own headers, cookies, proxy and rules for a new address.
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

impl HttpClient for reqwest::Client {
    fn send(
        &self,
        request: Request<Bytes>,
    ) -> BoxFuture<'_, Result<Response<Body>, TransportError>> {
        Box::pin(async move {
            let request = request.map(reqwest::Body::from);
            let request = reqwest::Request::try_from(request).map_err(broken)?;
            let answer = self.execute(request).await.map_err(broken)?;
            let (status, headers) = (answer.status(), answer.headers().clone());
            let parts = answer.bytes_stream().map(|part| part.map_err(broken));
            let mut answer = Response::new(Body::stream(parts));
            *answer.status_mut() = status;
            *answer.headers_mut() = headers;
            Ok(answer)
        })
    }
}

/// The address is not in the error, because a query can hold a secret.
fn broken(error: reqwest::Error) -> TransportError {
    let (kind, text) = if error.is_timeout() {
        (TransportErrorKind::TimedOut, "there was no answer in time")
    } else if error.is_connect() {
        (TransportErrorKind::Connect, "the server cannot be reached")
    } else if error.is_builder() || error.is_redirect() {
        (TransportErrorKind::Other, "the request is not possible")
    } else {
        (TransportErrorKind::Interrupted, "the connection broke")
    };
    TransportError::new(kind, text).with_source(error.without_url())
}
