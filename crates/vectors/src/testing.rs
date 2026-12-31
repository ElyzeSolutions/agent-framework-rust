//! A service that lives in the test, for a store that speaks JSON over HTTP.
//!
//! It keeps each request, and a closure gives the answers. It needs no network.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_transport::{
    Body, BoxFuture, Transport, TransportError, TransportErrorKind, TransportRequest,
    TransportResponse,
};
use http::{HeaderMap, HeaderValue, StatusCode};
use percent_encoding::percent_decode_str;
use serde_json::Value;

/// A request as the service got it.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Seen {
    /// The method, in capital letters.
    pub method: String,
    /// The path without its query. It can have escapes.
    pub path: String,
    /// The values of the query, without escapes.
    pub query: Vec<(String, String)>,
    /// The headers.
    pub headers: HeaderMap,
    /// The body. Null when it is empty.
    pub body: Value,
}

fn unescape(text: &str) -> String {
    percent_decode_str(text).decode_utf8_lossy().into_owned()
}

impl Seen {
    fn new(request: TransportRequest) -> Self {
        let (path, query) = request.path.split_once('?').unwrap_or((&request.path, ""));
        let query = query.split('&').filter(|part| !part.is_empty());
        let query = query.map(|part| {
            let (name, value) = part.split_once('=').unwrap_or((part, ""));
            (unescape(name), unescape(value))
        });
        Self {
            method: request.method.to_string(),
            path: path.to_owned(),
            query: query.collect(),
            headers: request.headers,
            body: serde_json::from_slice(&request.body).unwrap_or_default(),
        }
    }

    /// The parts of the path, without escapes.
    #[must_use]
    pub fn parts(&self) -> Vec<String> {
        self.path.split('/').map(unescape).collect()
    }

    /// The method and the path.
    #[must_use]
    pub fn line(&self) -> String {
        format!("{} {}", self.method, self.path)
    }

    /// A value of the query.
    #[must_use]
    pub fn param(&self, name: &str) -> Option<&str> {
        let mut query = self.query.iter();
        query.find_map(|(known, value)| (known == name).then_some(value.as_str()))
    }

    /// A header. An empty text when it is not there.
    #[must_use]
    pub fn header(&self, name: &str) -> &str {
        let value = self.headers.get(name);
        value
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
    }
}

/// What the service does with a request.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum Answer {
    /// A status with a JSON body.
    Json(u16, Value),
    /// A status with a text that is not JSON.
    Text(u16, String),
    /// A status with the header `Retry-After`, in seconds.
    Busy(u16, u32),
    /// The connection fails in this way.
    Broken(TransportErrorKind),
    /// No answer ever comes.
    Silence,
}

type Service = Box<dyn FnMut(&Seen) -> Answer + Send>;

struct State {
    seen: Vec<Seen>,
    service: Service,
}

/// The service. A clone is the same one.
#[derive(Clone)]
pub struct FakeService(Arc<Mutex<State>>);

impl FakeService {
    /// A service with these answers.
    pub fn new(service: impl FnMut(&Seen) -> Answer + Send + 'static) -> Self {
        Self(Arc::new(Mutex::new(State {
            seen: Vec::new(),
            service: Box::new(service),
        })))
    }

    /// A service that must not get a request. It answers with the status 500, and the test sees the request.
    #[must_use]
    pub fn unused() -> Self {
        Self::new(|_| Answer::Text(500, "nobody expected a request".to_owned()))
    }

    /// Gives these answers one after the other, and then the last one again and again.
    #[must_use]
    pub fn in_order(answers: Vec<Answer>) -> Self {
        let mut answers = answers.into_iter().peekable();
        Self::new(move |_| {
            let next = answers.next();
            let next = next.unwrap_or_else(|| Answer::Text(500, "no answer is left".to_owned()));
            if answers.peek().is_none() {
                answers = vec![next.clone()].into_iter().peekable();
            }
            next
        })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The requests until now, in order.
    #[must_use]
    pub fn seen(&self) -> Vec<Seen> {
        self.lock().seen.clone()
    }

    /// The requests with this method and an end of the path.
    #[must_use]
    pub fn find(&self, method: &str, end: &str) -> Vec<Seen> {
        let all = self.seen().into_iter();
        all.filter(|seen| seen.method == method && seen.path.ends_with(end))
            .collect()
    }

    /// Forgets the requests.
    pub fn forget(&self) {
        self.lock().seen.clear();
    }
}

impl Transport for FakeService {
    fn send(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        Box::pin(async move {
            // Another task can work between two requests, as with a real service.
            tokio::task::yield_now().await;
            let seen = Seen::new(request);
            let answer = {
                let mut state = self.lock();
                state.seen.push(seen.clone());
                (state.service)(&seen)
            };
            let mut headers = HeaderMap::new();
            let (status, body) = match answer {
                Answer::Json(status, body) => (status, body.to_string()),
                Answer::Text(status, body) => (status, body),
                Answer::Busy(status, seconds) => {
                    headers.insert("retry-after", HeaderValue::from(seconds));
                    (status, String::new())
                }
                Answer::Broken(kind) => return Err(TransportError::new(kind, "fake")),
                Answer::Silence => std::future::pending().await,
            };
            let status = StatusCode::from_u16(status).unwrap_or_default();
            // The service has no body for this status.
            let body = if status == StatusCode::NO_CONTENT {
                String::new()
            } else {
                body
            };
            Ok(TransportResponse::new(status, headers, Body::full(body)))
        })
    }

    fn server_address(&self) -> Option<&str> {
        Some("fake.test")
    }
}
