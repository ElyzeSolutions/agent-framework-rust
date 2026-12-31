//! The ready client.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, Result};
use agent_framework_transport::{Body, TransportError, TransportErrorKind};
use bytes::Bytes;
use futures_util::StreamExt as _;
use http::header::ACCEPT_ENCODING;
use http::{HeaderMap, HeaderValue, Request, Response};
use reqwest::redirect::Policy;

use super::client::HttpClient;

/// A client that keeps nothing between two requests: two workflows can share it.
pub(super) fn own_client(
    connect: Duration,
    silence: Option<Duration>,
) -> Result<Arc<dyn HttpClient>> {
    let encodings = HeaderValue::from_static("gzip, deflate");
    let mut client = reqwest::Client::builder()
        .redirect(Policy::none())
        .connect_timeout(connect)
        .default_headers(HeaderMap::from_iter([(ACCEPT_ENCODING, encodings)]))
        // The handler decodes itself, because it counts the bytes.
        .no_gzip()
        .no_deflate()
        .no_brotli()
        .no_zstd();
    if let Some(silence) = silence {
        client = client.read_timeout(silence);
    }
    Ok(Arc::new(client.build().map_err(Error::other)?))
}

impl HttpClient for reqwest::Client {
    fn send(
        &self,
        request: Request<Bytes>,
    ) -> BoxFuture<'_, std::result::Result<Response<Body>, TransportError>> {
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
