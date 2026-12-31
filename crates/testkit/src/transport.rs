//! A service that gives prepared HTTP answers.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_transport::{
    Body, BoxFuture, SocketAnswer, Transport, TransportError, TransportErrorKind, TransportRequest,
    TransportResponse,
};
use http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use serde_json::Value;

use crate::FakeSocket;

/// What the fake service does with one request.
#[derive(Clone)]
pub enum HttpReply {
    /// Answers with this status, these headers and this body.
    Answer(StatusCode, HeaderMap, String),
    /// Gives no answer.
    Fail(TransportErrorKind),
    /// Opens a web socket.
    Socket(FakeSocket),
    /// Is silent. Only a drop ends the request.
    Silent,
    /// Looks at the request first.
    Decide(Arc<dyn Fn(&TransportRequest) -> HttpReply + Send + Sync>),
}

impl HttpReply {
    /// A good answer with JSON.
    #[must_use]
    pub fn json(json: &Value) -> Self {
        Self::status(StatusCode::OK, json.to_string())
    }

    /// An answer with a status and a body.
    pub fn status(status: StatusCode, body: impl Into<String>) -> Self {
        Self::Answer(status, HeaderMap::new(), body.into())
    }

    /// An answer that depends on the request.
    pub fn decide(rule: impl Fn(&TransportRequest) -> Self + Send + Sync + 'static) -> Self {
        Self::Decide(Arc::new(rule))
    }

    /// Adds a header to an answer.
    #[must_use]
    pub fn with_header(mut self, name: &'static str, value: &'static str) -> Self {
        if let Self::Answer(_, headers, _) = &mut self {
            let name = HeaderName::from_static(name);
            headers.insert(name, HeaderValue::from_static(value));
        }
        self
    }
}

#[derive(Default)]
struct State {
    replies: Mutex<VecDeque<HttpReply>>,
    otherwise: Mutex<Option<HttpReply>>,
    sent: Mutex<Vec<TransportRequest>>,
}

/// A transport that keeps each request and gives prepared answers in their order. Copies are the same service.
#[derive(Clone, Default)]
pub struct FakeTransport(Arc<State>);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl FakeTransport {
    /// A service that answers each request with the status 200 and an empty body.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds an answer for the next request that has none.
    #[must_use]
    pub fn reply(self, reply: HttpReply) -> Self {
        lock(&self.0.replies).push_back(reply);
        self
    }

    /// Sets the answer for each request after the prepared ones.
    #[must_use]
    pub fn otherwise(self, reply: HttpReply) -> Self {
        *lock(&self.0.otherwise) = Some(reply);
        self
    }

    /// All requests so far.
    #[must_use]
    pub fn sent(&self) -> Vec<TransportRequest> {
        lock(&self.0.sent).clone()
    }

    /// The method and the path of each request so far.
    #[must_use]
    pub fn paths(&self) -> Vec<String> {
        let line = |request: &TransportRequest| format!("{} {}", request.method, request.path);
        lock(&self.0.sent).iter().map(line).collect()
    }

    /// The body of each request so far. A body that is no JSON is `null`.
    #[must_use]
    pub fn bodies(&self) -> Vec<Value> {
        let body = |request: &TransportRequest| serde_json::from_slice(&request.body);
        let sent = lock(&self.0.sent);
        sent.iter()
            .map(body)
            .map(Result::unwrap_or_default)
            .collect()
    }

    fn take(&self, request: &TransportRequest) -> HttpReply {
        lock(&self.0.sent).push(request.clone());
        let next = lock(&self.0.replies).pop_front();
        let next = next.or_else(|| lock(&self.0.otherwise).clone());
        let mut next = next.unwrap_or_else(|| HttpReply::status(StatusCode::OK, ""));
        while let HttpReply::Decide(rule) = next {
            next = rule(request);
        }
        next
    }
}

impl Transport for FakeTransport {
    fn send(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        Box::pin(async move {
            match self.take(&request) {
                HttpReply::Answer(status, headers, body) => {
                    Ok(TransportResponse::new(status, headers, Body::full(body)))
                }
                HttpReply::Fail(kind) => Err(TransportError::new(kind, "the fake service fails")),
                HttpReply::Silent | HttpReply::Socket(_) | HttpReply::Decide(_) => {
                    std::future::pending().await
                }
            }
        })
    }

    fn connect(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<SocketAnswer, TransportError>> {
        Box::pin(async move {
            match self.take(&request) {
                HttpReply::Socket(socket) => Ok(SocketAnswer::Open(socket.open())),
                HttpReply::Answer(status, headers, body) => Ok(SocketAnswer::Refused(
                    TransportResponse::new(status, headers, Body::full(body)),
                )),
                HttpReply::Fail(kind) => Err(TransportError::new(kind, "the fake service fails")),
                HttpReply::Silent | HttpReply::Decide(_) => std::future::pending().await,
            }
        })
    }
}
