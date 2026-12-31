//! HTTP requests of a workflow. The definition says what to send, and a handler of the program decides whether and how it goes out.

mod address;
mod client;
mod decode;
mod handler;
#[cfg(feature = "http")]
mod ready;

use std::fmt;
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::Result;

pub use client::HttpClient;
pub use handler::DefaultHttpRequestHandler;
#[cfg(feature = "mcp")]
pub(crate) use handler::check_headers;

pub(crate) use address::{Allowed, without_secrets};

/// One request of a workflow.
///
/// `Debug` shows no value of a header, of the query or of the body: each can hold a secret.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct HttpRequestInfo {
    /// The method, for example `GET`. The ready handler writes it in capitals.
    pub method: String,
    /// The address. It can have a query already.
    pub url: String,
    /// The headers in the order of the definition. The ready handler refuses `Host`, because it could name another server.
    pub headers: Vec<(String, String)>,
    /// More parameters for the query, not encoded yet. The handler adds them after the query of `url`.
    pub query_parameters: Vec<(String, String)>,
    /// The body. An empty text is a body, too.
    pub body: Option<String>,
    /// The type of the body. A header `Content-Type` wins over it.
    pub body_content_type: Option<String>,
    /// The longest time of the whole request.
    pub timeout: Option<Duration>,
    /// The name of a connection of the program, for example to choose credentials.
    pub connection_name: Option<String>,
}

impl HttpRequestInfo {
    /// A request without headers and without a body.
    pub fn new(method: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            method: method.into(),
            url: url.into(),
            ..Self::default()
        }
    }
}

fn names(pairs: &[(String, String)]) -> Vec<&str> {
    pairs.iter().map(|(name, _)| name.as_str()).collect()
}

impl fmt::Debug for HttpRequestInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpRequestInfo")
            .field("method", &self.method)
            .field("url", &without_secrets(&self.url))
            .field("headers", &names(&self.headers))
            .field("query_parameters", &names(&self.query_parameters))
            .field("body_bytes", &self.body.as_ref().map(String::len))
            .field("body_content_type", &self.body_content_type)
            .field("timeout", &self.timeout)
            .field("connection_name", &self.connection_name)
            .finish()
    }
}

/// The answer to a request.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct HttpRequestResult {
    /// The status, for example 200.
    pub status: u16,
    /// The headers. A name can come more than one time.
    pub headers: Vec<(String, String)>,
    /// The body as a text.
    pub body: String,
}

impl HttpRequestResult {
    /// An answer without headers.
    pub fn new(status: u16, body: impl Into<String>) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: body.into(),
        }
    }

    /// Adds a header.
    #[must_use]
    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    /// True for 200 to 299.
    #[must_use]
    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

impl fmt::Debug for HttpRequestResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpRequestResult")
            .field("status", &self.status)
            .field("headers", &names(&self.headers))
            .field("body_bytes", &self.body.len())
            .finish()
    }
}

/// Sends the requests of the action `HttpRequestAction`. Without a handler no workflow can have this action.
///
/// The address and the headers come from a definition, and a formula can put data from outside into them. So a handler must decide
/// which addresses it allows. [`DefaultHttpRequestHandler`] does it with a list.
pub trait HttpRequestHandler: Send + Sync {
    /// Sends one request. When the caller drops the future, the request must stop.
    ///
    /// # Errors
    ///
    /// There is no answer. An answer with any status is no error here.
    fn send(&self, request: HttpRequestInfo) -> BoxFuture<'_, Result<HttpRequestResult>>;
}

#[deny(clippy::missing_trait_methods)]
impl<H: HttpRequestHandler + ?Sized> HttpRequestHandler for std::sync::Arc<H> {
    fn send(&self, request: HttpRequestInfo) -> BoxFuture<'_, Result<HttpRequestResult>> {
        (**self).send(request)
    }
}
