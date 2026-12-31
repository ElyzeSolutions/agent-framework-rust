//! What each answer of the server gets: the id of the request, the name of the software, and a line in the log.

use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::time::Instant;

use agent_framework_hosting::HostError;
use axum::extract::{Request, State};
use axum::middleware::Next;
use axum::response::Response;
use futures_util::FutureExt as _;
use http::{HeaderMap, HeaderName, HeaderValue, StatusCode};

use super::{ErrorSource, error_response};
use crate::headers;

/// The id of a request, in its extensions.
#[derive(Debug, Clone)]
pub(crate) struct RequestId(pub(crate) Arc<str>);

/// Longer ids of a caller would fill the log.
const LONGEST_ID: usize = 256;

fn header<'a>(map: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let text = map.get(name)?.to_str().ok()?.trim();
    (!text.is_empty() && text.len() <= LONGEST_ID).then_some(text)
}

/// The id of the trace of the caller, the id that the caller gave, or a new one.
fn request_id(map: &HeaderMap) -> Arc<str> {
    let trace = header(map, headers::TRACE).and_then(|trace| {
        let mut parts = trace.split('-');
        let id = parts.nth(1)?;
        let is_id = id.len() == 32 && id.bytes().all(|letter| letter.is_ascii_hexdigit());
        let is_real = id.bytes().any(|letter| letter != b'0');
        (is_id && is_real && parts.count() >= 2).then_some(id)
    });
    match trace.or_else(|| header(map, headers::REQUEST_ID)) {
        Some(id) => id.into(),
        None => uuid::Uuid::new_v4().simple().to_string().into(),
    }
}

pub(super) async fn around(
    State(version): State<HeaderValue>,
    mut request: Request,
    next: Next,
) -> Response {
    let id = request_id(request.headers());
    request.extensions_mut().insert(RequestId(Arc::clone(&id)));
    let (method, path) = (request.method().clone(), request.uri().path().to_owned());
    let client_id = header(request.headers(), headers::CLIENT_REQUEST_ID).map(str::to_owned);
    let start = Instant::now();
    // A panic would else close the connection without an answer and without a line in the log.
    let answer = AssertUnwindSafe(next.run(request)).catch_unwind().await;
    let mut response = answer.unwrap_or_else(|_| {
        tracing::error!(request_id = %id, "a request panicked");
        let status = StatusCode::INTERNAL_SERVER_ERROR;
        error_response(
            status,
            "internal_error",
            HostError::INTERNAL,
            ErrorSource::Platform,
        )
    });
    let status = response.status().as_u16();
    let milliseconds = start.elapsed().as_millis();
    let client_id = client_id.as_deref();
    if status >= 400 {
        // Safe in a log: `method` and `milliseconds` are facts, and `path` has no query: only the route and ids.
        tracing::warn!(%method, path, status, milliseconds, request_id = %id, client_id, "a request failed");
    } else {
        // Safe in a log: `method` and `milliseconds` are facts, and `path` has no query: only the route and ids.
        tracing::info!(%method, path, status, milliseconds, request_id = %id, client_id, "a request ended");
    }
    let map = response.headers_mut();
    if let Ok(id) = HeaderValue::from_str(&id) {
        map.insert(HeaderName::from_static(headers::REQUEST_ID), id);
    }
    map.insert(HeaderName::from_static(headers::SERVER), version);
    response
}
