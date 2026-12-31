//! What a caller sends over HTTP.

mod accept;
mod agent;
mod body;
mod finite;
mod flag;
mod wait;
mod workflow;

pub(crate) use accept::workflow_format;
pub(crate) use agent::check_session;
pub use agent::{AgentCall, Refusal};
pub use body::AnswerFormat;
pub use workflow::WorkflowCall;
pub(crate) use workflow::answer_of;

use std::collections::BTreeMap;
use std::fmt;

use bytes::Bytes;
use http::{HeaderMap, HeaderName, HeaderValue, Method};

/// One request over HTTP, as the Functions host gives it.
///
/// The headers and the address can have the key of the function. So `Debug` shows neither of them, and no part of the body.
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct HttpRequest {
    /// The method.
    pub method: Method,
    /// The complete address. It can have the key of the function.
    pub url: String,
    /// The headers.
    pub headers: HeaderMap,
    /// The values after the `?`.
    pub query: BTreeMap<String, String>,
    /// The values of the names in the route, for example `instanceId`.
    pub route: BTreeMap<String, String>,
    /// The body.
    pub body: Bytes,
}

impl HttpRequest {
    /// A request without headers, values and body.
    pub fn new(method: Method, url: impl Into<String>) -> Self {
        Self {
            method,
            url: url.into(),
            ..Self::default()
        }
    }

    /// Adds a header. One that HTTP does not allow is left out.
    #[must_use]
    pub fn with_header(mut self, name: &str, value: &str) -> Self {
        let name = HeaderName::from_bytes(name.as_bytes());
        if let (Ok(name), Ok(value)) = (name, HeaderValue::from_str(value)) {
            self.headers.append(name, value);
        }
        self
    }

    /// Sets a value of the query.
    #[must_use]
    pub fn with_query(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.query.insert(name.into(), value.into());
        self
    }

    /// Sets a value of the route.
    #[must_use]
    pub fn with_route(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.route.insert(name.into(), value.into());
        self
    }

    /// Sets the body.
    #[must_use]
    pub fn with_body(mut self, body: impl Into<Bytes>) -> Self {
        self.body = body.into();
        self
    }

    /// The text of a header. `None` also for one that is no text.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name)?.to_str().ok()
    }
}

impl fmt::Debug for HttpRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpRequest")
            .field("method", &self.method)
            .field("body_bytes", &self.body.len())
            .finish_non_exhaustive()
    }
}
