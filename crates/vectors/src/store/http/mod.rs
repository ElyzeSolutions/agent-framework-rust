//! A store whose service speaks JSON over HTTP.
//!
//! [`JsonService`] sends a [`Call`] over a [`Transport`] and reads the answer. It knows nothing about one service: the store says what a
//! status means. A store crate uses the feature `http` of this crate, and its tests the feature `testing`.

mod error;

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_transport::{Transport, TransportRequest};
use http::header::{ACCEPT, CONTENT_TYPE, RETRY_AFTER, USER_AGENT};
use http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::Value;

pub use error::ServiceError;

/// A page of records with big vectors is long, but not longer than this.
const LONGEST_ANSWER: usize = 256 * 1024 * 1024;
/// The longest wait that a service can ask for.
const LONGEST_WAIT: Duration = Duration::from_secs(30);
const PRODUCT: &str = concat!("agent-framework-rust/", env!("CARGO_PKG_VERSION"));
/// The letters that never need an escape in an address.
const PLAIN: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

/// Escapes a name for one part of a path or for a value of a query.
///
/// The parts `.` and `..` change a path also when they are escaped. A store must refuse such a name.
#[must_use]
pub fn escape(text: &str) -> String {
    utf8_percent_encode(text, PLAIN).to_string()
}

/// One request.
#[derive(Clone)]
pub struct Call {
    method: Method,
    path: String,
    headers: HeaderMap,
    body: Option<Value>,
}

impl Call {
    /// A request to a path below the address of the service. The caller has escaped the names in it.
    pub fn new(method: Method, path: impl Into<String>) -> Self {
        Self {
            method,
            path: path.into(),
            headers: HeaderMap::new(),
            body: None,
        }
    }

    /// Adds a value to the query of the address.
    #[must_use]
    pub fn query(mut self, name: &str, value: impl fmt::Display) -> Self {
        let sign = if self.path.contains('?') { '&' } else { '?' };
        let value = escape(&value.to_string());
        self.path = format!("{}{sign}{}={value}", self.path, escape(name));
        self
    }

    /// Adds a header.
    #[must_use]
    pub fn header(mut self, name: HeaderName, value: HeaderValue) -> Self {
        self.headers.insert(name, value);
        self
    }

    /// Sets the body.
    #[must_use]
    pub fn body(mut self, body: Value) -> Self {
        self.body = Some(body);
        self
    }
}

/// An answer with a good status.
#[derive(Clone)]
#[non_exhaustive]
pub struct Reply {
    /// The status, from 200 to 299.
    pub status: StatusCode,
    /// The headers.
    pub headers: HeaderMap,
    /// The body. Null when it is empty.
    pub body: Value,
}

/// Sends requests with JSON to one service.
#[derive(Clone)]
pub struct JsonService {
    name: &'static str,
    transport: Arc<dyn Transport>,
    time_limit: Duration,
    retries: u32,
}

impl fmt::Debug for JsonService {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("JsonService")
            .field("name", &self.name)
            .field("server", &self.transport.server_address())
            .field("time_limit", &self.time_limit)
            .finish_non_exhaustive()
    }
}

impl JsonService {
    /// A service with this name in messages. The transport knows the address and the credential.
    pub fn new(name: &'static str, transport: Arc<dyn Transport>) -> Self {
        Self {
            name,
            transport,
            time_limit: Duration::from_mins(5),
            retries: 0,
        }
    }

    /// Ends one request after this time. The default is 5 minutes.
    #[must_use]
    pub fn with_time_limit(mut self, limit: Duration) -> Self {
        self.time_limit = limit;
        self
    }

    /// Sends a request again, up to so many times, when the service says that it is busy (429 or 503). It did nothing then. The default
    /// is 0.
    #[must_use]
    pub fn with_retries(mut self, retries: u32) -> Self {
        self.retries = retries;
        self
    }

    /// Sends a request.
    ///
    /// # Errors
    ///
    /// There is no answer, the status is not good, or the body is not JSON.
    pub async fn send(&self, call: Call) -> Result<Reply, ServiceError> {
        let body = match &call.body {
            Some(body) => serde_json::to_vec(body).map_err(|error| {
                ServiceError::new(self.name, "cannot get this request").with_source(error)
            })?,
            None => Vec::new(),
        };
        let mut request = TransportRequest::new(call.method, call.path, body);
        let json = HeaderValue::from_static("application/json");
        request.headers.insert(ACCEPT, json.clone());
        request
            .headers
            .insert(USER_AGENT, HeaderValue::from_static(PRODUCT));
        if call.body.is_some() {
            request.headers.insert(CONTENT_TYPE, json);
        }
        request.headers.extend(call.headers);
        let mut tries = 0;
        loop {
            let answer = tokio::time::timeout(self.time_limit, self.once(request.clone())).await;
            let error = match answer {
                Ok(Ok(reply)) => return Ok(reply),
                Ok(Err(error)) => error,
                Err(_) => return Err(ServiceError::timed_out(self.name)),
            };
            if tries >= self.retries || !matches!(error.status(), Some(429 | 503)) {
                return Err(error);
            }
            let wait = Duration::from_millis(800).saturating_mul(1 << tries.min(5));
            let wait = error.retry_after().unwrap_or(wait).min(LONGEST_WAIT);
            tokio::time::sleep(wait).await;
            tries += 1;
        }
    }

    async fn once(&self, request: TransportRequest) -> Result<Reply, ServiceError> {
        let failed = |error| ServiceError::of_transport(self.name, error);
        let answer = self.transport.send(request).await.map_err(failed)?;
        let (status, headers) = (answer.status, answer.headers);
        let bytes = answer.body.read(LONGEST_ANSWER).await.map_err(failed)?;
        if !status.is_success() {
            let wait = headers.get(RETRY_AFTER).and_then(|wait| wait.to_str().ok());
            let wait = wait.and_then(|wait| wait.trim().parse().ok());
            let text = String::from_utf8_lossy(&bytes).into_owned();
            return Err(ServiceError::of_status(self.name, status.as_u16(), text)
                .with_retry_after(wait.map(Duration::from_secs)));
        }
        let body = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).map_err(|error| {
                ServiceError::invalid(self.name, "is not JSON").with_source(error)
            })?
        };
        Ok(Reply {
            status,
            headers,
            body,
        })
    }
}
