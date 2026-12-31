//! Events as an answer.

use std::convert::Infallible;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::response::Response;
use futures_util::{Stream, StreamExt as _, stream};
use http::{HeaderValue, header};

/// An answer with these events, which already have the form of [`sse`](crate::sse).
///
/// When the caller closes the connection, the stream is dropped. After `silence` without an event the caller gets a comment.
#[must_use]
pub fn events<S>(frames: S, silence: Duration) -> Response
where
    S: Stream<Item = String> + Send + 'static,
{
    let frames = Box::pin(frames);
    let frames = stream::unfold(frames, move |mut frames| async move {
        let frame = match tokio::time::timeout(silence, frames.next()).await {
            Ok(frame) => Bytes::from(frame?),
            Err(_) => Bytes::from_static(b": still here\n\n"),
        };
        Some((Ok::<_, Infallible>(frame), frames))
    });
    let mut response = Response::new(Body::from_stream(frames));
    let headers = response.headers_mut();
    let kind = HeaderValue::from_static("text/event-stream; charset=utf-8");
    headers.insert(header::CONTENT_TYPE, kind);
    let cache = HeaderValue::from_static("no-cache, no-store");
    headers.insert(header::CACHE_CONTROL, cache);
    // Some proxies collect an answer before they pass it on.
    headers.insert("x-accel-buffering", HeaderValue::from_static("no"));
    response
}
