use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::Bytes;
use http::{Extensions, HeaderMap, Method};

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

/// The body can hold data of people, so only its size is shown.
impl fmt::Debug for TransportRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TransportRequest")
            .field("method", &self.method)
            .field("path", &self.path)
            .field("body_bytes", &self.body.len())
            .field("call", &self.call)
            .finish_non_exhaustive()
    }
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
    /// The longest silence between two parts of the body.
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
