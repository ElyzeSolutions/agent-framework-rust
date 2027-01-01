use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::Bytes;
use http::header::CONTENT_TYPE;
use http::{Extensions, HeaderMap, HeaderValue, Method};

/// One request of a model client.
#[derive(Clone)]
#[non_exhaustive]
pub struct TransportRequest {
    /// The HTTP method.
    pub method: Method,
    /// The path below the address of the service, without a slash at the start, for example `responses` or `responses/resp_1`.
    /// It can have a query.
    pub path: String,
    /// The headers that the client needs. There is no credential in them.
    pub headers: HeaderMap,
    /// The complete body. A clone shares the bytes.
    pub body: Bytes,
    /// What the transport can know about the call without reading the body.
    pub call: CallInfo,
}

impl TransportRequest {
    /// A request without headers and with empty call data.
    pub fn new(method: Method, path: impl Into<String>, body: impl Into<Bytes>) -> Self {
        Self {
            method,
            path: path.into(),
            headers: HeaderMap::new(),
            body: body.into(),
            call: CallInfo::default(),
        }
    }
}

/// The body can hold data of people, and a header or a query can hold a credential. So only sizes and names are shown.
impl fmt::Debug for TransportRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TransportRequest")
            .field("method", &self.method)
            .field("path", &without_query(&self.path))
            .field("headers", &HeaderNames(&self.headers))
            .field("body_bytes", &self.body.len())
            .field("call", &self.call)
            .finish_non_exhaustive()
    }
}

/// The path up to its query.
fn without_query(path: &str) -> String {
    match path.find(['?', '#']) {
        Some(end) => format!("{}?***", path.get(..end).unwrap_or_default()),
        None => path.to_owned(),
    }
}

/// Shows the names of headers and not their values: a value can be a credential or a cookie.
///
/// ```
/// # use agent_framework_transport::HeaderNames;
/// # use http::{HeaderMap, HeaderValue, header::COOKIE};
/// let headers = HeaderMap::from_iter([(COOKIE, HeaderValue::from_static("session=1"))]);
/// assert_eq!(format!("{:?}", HeaderNames(&headers)), r#"{"cookie"}"#);
/// ```
#[derive(Clone, Copy)]
pub struct HeaderNames<'a>(pub &'a HeaderMap);

impl fmt::Debug for HeaderNames<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.0.keys()).finish()
    }
}

/// True when the header `Content-Type` names this media type, for example `text/event-stream`. Its parameters and the case of its
/// letters say nothing.
#[must_use]
pub fn has_media_type(headers: &HeaderMap, media_type: &str) -> bool {
    let kind = headers.get(CONTENT_TYPE).map(HeaderValue::as_bytes);
    let kind = kind.and_then(|kind| kind.split(|byte| *byte == b';').next());
    kind.is_some_and(|kind| {
        kind.trim_ascii()
            .eq_ignore_ascii_case(media_type.as_bytes())
    })
}

/// Data about a model call that is not a part of the HTTP request.
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct CallInfo {
    /// The model or deployment that the request names. Use it for limits per model.
    pub model: Option<Arc<str>>,
    /// The client expects a stream of events, not one JSON document.
    pub streamed: bool,
    /// An id that all model calls of one run share.
    pub run_id: Option<Arc<str>>,
    /// The number of the model call in its run. The first one is 1.
    pub call_index: Option<u32>,
    /// The time when the whole run must be finished. Do not start a try after it.
    pub deadline: Option<Instant>,
    /// The longest wait for the start of the answer, and the longest silence between two parts of its body.
    pub idle_timeout: Option<Duration>,
    /// Values of your program, by type: who asks, which budget pays, and so on. They come from the options of the run and pass
    /// through the framework unchanged.
    pub context: Extensions,
}

impl fmt::Debug for CallInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CallInfo")
            .field("model", &self.model)
            .field("streamed", &self.streamed)
            .field("run_id", &self.run_id)
            .field("call_index", &self.call_index)
            .field("idle_timeout", &self.idle_timeout)
            .finish_non_exhaustive()
    }
}
