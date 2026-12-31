use std::fmt;
use std::pin::Pin;
use std::task::{Context, Poll};

use bytes::Bytes;
use futures_core::Stream;
use http::{HeaderMap, StatusCode};

use crate::{HeaderNames, TransportError};

/// The answer of the service: its head, and a body that still arrives.
#[non_exhaustive]
pub struct TransportResponse {
    /// The status, whatever it is.
    pub status: StatusCode,
    /// The headers of the answer.
    pub headers: HeaderMap,
    /// The body. Drop it to stop the request.
    pub body: Body,
}

/// A header can hold a cookie, so only the names are shown.
impl fmt::Debug for TransportResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TransportResponse")
            .field("status", &self.status)
            .field("headers", &HeaderNames(&self.headers))
            .field("body", &self.body)
            .finish()
    }
}

impl TransportResponse {
    /// Puts an answer together.
    #[must_use]
    pub fn new(status: StatusCode, headers: HeaderMap, body: Body) -> Self {
        Self {
            status,
            headers,
            body,
        }
    }
}

type Parts = Pin<Box<dyn Stream<Item = Result<Bytes, TransportError>> + Send>>;

/// The parts of a body, in the order in which they arrive.
pub struct Body(Parts);

impl Body {
    /// A body that arrives in parts.
    pub fn stream(
        parts: impl Stream<Item = Result<Bytes, TransportError>> + Send + 'static,
    ) -> Self {
        Self(Box::pin(parts))
    }

    /// A body that is complete already.
    pub fn full(bytes: impl Into<Bytes>) -> Self {
        Self::stream(Once(Some(bytes.into())))
    }

    /// Reads the whole body. It stops with an error when the body is longer than `limit` bytes.
    ///
    /// # Errors
    ///
    /// The error of the transport, or [`TransportErrorKind::TooLong`](crate::TransportErrorKind::TooLong).
    pub async fn read(mut self, limit: usize) -> Result<Bytes, TransportError> {
        let mut all: Vec<u8> = Vec::new();
        while let Some(part) = std::future::poll_fn(|cx| self.0.as_mut().poll_next(cx)).await {
            let part = part?;
            if all.len().saturating_add(part.len()) > limit {
                return Err(TransportError::too_long(limit));
            }
            all.extend_from_slice(&part);
        }
        Ok(all.into())
    }
}

impl Stream for Body {
    type Item = Result<Bytes, TransportError>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.as_mut().poll_next(cx)
    }
}

impl fmt::Debug for Body {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Body")
    }
}

struct Once(Option<Bytes>);

impl Stream for Once {
    type Item = Result<Bytes, TransportError>;

    fn poll_next(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Poll::Ready(self.0.take().filter(|bytes| !bytes.is_empty()).map(Ok))
    }
}
