//! Passes one request on to a server, and its answer back.

use std::sync::Arc;

use agent_framework_transport::{Body, TransportRequest};
use axum::body::Body as WebBody;
use axum::response::Response;
use bytes::Bytes;
use futures_util::{StreamExt as _, stream};
use http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header};

use super::Site;
use super::backend::Backend;
use super::capture::{AnswerCapture, EventCapture};
use crate::refusal::{Answer, Refusal};

/// A request for a server.
pub(super) struct Forward<'a> {
    pub method: Method,
    /// The path with its question, without a slash at the start.
    pub path: String,
    pub headers: &'a HeaderMap,
    pub body: Bytes,
    /// The trace that belongs to the response of this request.
    pub trace: Option<Trace>,
}

/// The place of the spans of one response at the dashboard.
#[derive(Debug, Clone)]
pub(super) struct Trace {
    pub trace_id: String,
    pub entity_id: String,
}

/// These belong to one connection and not to the request.
const OF_CONNECTION: [&str; 10] = [
    "connection",
    "content-length",
    "host",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
];

/// The headers that go on. The header `connection` can name more that do not.
fn passed(headers: &HeaderMap) -> impl Iterator<Item = (&HeaderName, &HeaderValue)> {
    let named = headers.get_all(header::CONNECTION).iter();
    let named = named.filter_map(|value| value.to_str().ok());
    let named: Vec<String> = named
        .flat_map(|value| value.split(','))
        .map(|name| name.trim().to_ascii_lowercase())
        .collect();
    headers.iter().filter(move |(name, _)| {
        let name = name.as_str();
        !OF_CONNECTION.contains(&name) && !named.iter().any(|one| one == name)
    })
}

/// The headers for the server. It must not see from which page the request comes, because its own check would refuse it. A cookie
/// belongs to the browser and to other programs of this computer, so no server gets it.
fn request_headers(
    site: &Site,
    backend: &Backend,
    asked: &HeaderMap,
    trace: Option<&Trace>,
) -> HeaderMap {
    let mut headers = HeaderMap::new();
    for (name, value) in passed(asked) {
        let text = name.as_str();
        let is_of_page = text == "origin" || text == "cookie" || text.starts_with("sec-fetch-");
        // This token is for the server in front.
        let is_own_token = *name == header::AUTHORIZATION && site.access.token().is_some();
        if !is_of_page && !is_own_token {
            headers.append(name.clone(), value.clone());
        }
    }
    add_token(&mut headers, backend);
    // The id of the response must be readable here.
    let plain = HeaderValue::from_static("identity");
    headers.insert(header::ACCEPT_ENCODING, plain);
    if let Some(trace) = trace {
        headers.remove("tracestate");
        let span = uuid::Uuid::new_v4().as_u64_pair().0;
        let parent = format!("00-{}-{span:016x}-01", trace.trace_id);
        if let Ok(parent) = HeaderValue::from_str(&parent) {
            headers.insert("traceparent", parent);
        }
    }
    headers
}

pub(super) fn add_token(headers: &mut HeaderMap, backend: &Backend) {
    if let Some(token) = &backend.token
        && let Ok(mut value) = HeaderValue::from_str(&format!("Bearer {}", token.expose()))
    {
        value.set_sensitive(true);
        headers.insert(header::AUTHORIZATION, value);
    }
}

fn unreached(backend: &Backend) -> Refusal {
    let text = format!("The server '{}' did not answer", backend.name);
    Refusal::detail(StatusCode::BAD_GATEWAY, text)
}

/// Reads the id of a response while its bytes go by.
enum Capture {
    Events(EventCapture),
    Whole(AnswerCapture),
}

impl Capture {
    fn read(&mut self, part: &[u8]) {
        match self {
            Self::Events(capture) => capture.read(part),
            Self::Whole(capture) => capture.read(part),
        }
    }

    fn id(&self) -> Option<String> {
        match self {
            Self::Events(capture) => capture.id().map(str::to_owned),
            Self::Whole(capture) => capture.finish(),
        }
    }
}

/// Sends the request and gives the answer as it arrives.
pub(super) async fn forward(
    site: &Arc<Site>,
    backend: &Arc<Backend>,
    forward: Forward<'_>,
) -> Answer<Response> {
    let trace = forward.trace;
    let mut request = TransportRequest::new(forward.method, forward.path, forward.body);
    request.headers = request_headers(site, backend, forward.headers, trace.as_ref());
    let answer = backend.transport.send(request).await;
    let answer = answer.map_err(|error| {
        let kind = error.kind();
        tracing::warn!(backend = backend.name, ?kind, "a server did not answer");
        unreached(backend)
    })?;
    let kind = answer.headers.get(header::CONTENT_TYPE);
    let kind = kind.and_then(|kind| kind.to_str().ok()).unwrap_or_default();
    let is_stream = kind.trim_start().starts_with("text/event-stream");
    if let Some(id) = answer.headers.get("x-response-id") {
        // So the screen can go on with the response after a lost connection.
        let id = id.to_str().unwrap_or_default();
        site.responses.set(id, Arc::clone(backend));
    }
    let capture = trace.filter(|_| answer.status.is_success()).map(|trace| {
        let capture = if is_stream {
            Capture::Events(EventCapture::default())
        } else {
            Capture::Whole(AnswerCapture::default())
        };
        (capture, trace)
    });
    let mut response = Response::new(watched(Arc::clone(site), answer.body, capture));
    *response.status_mut() = answer.status;
    let headers = response.headers_mut();
    for (name, value) in passed(&answer.headers) {
        let text = name.as_str();
        // This server alone decides which pages can read an answer.
        if !text.starts_with("access-control-") && text != "set-cookie" {
            headers.append(name.clone(), value.clone());
        }
    }
    if is_stream {
        let cache = HeaderValue::from_static("no-cache");
        headers.insert(header::CACHE_CONTROL, cache);
    }
    Ok(response)
}

/// The body of the answer. After its complete end the trace gets the id of the response. An answer that broke off gets none.
fn watched(site: Arc<Site>, body: Body, capture: Option<(Capture, Trace)>) -> WebBody {
    let start = Some((site, body, capture));
    WebBody::from_stream(stream::unfold(start, |state| async {
        let (site, mut body, mut capture) = state?;
        match body.next().await {
            Some(Ok(part)) => {
                if let Some((capture, _)) = &mut capture {
                    capture.read(&part);
                }
                Some((Ok(part), Some((site, body, capture))))
            }
            Some(Err(error)) => Some((Err(error), None)),
            None => {
                if let Some((capture, trace)) = capture
                    && let Some(id) = capture.id()
                {
                    site.traces.set(&id, trace);
                }
                None
            }
        }
    }))
}
