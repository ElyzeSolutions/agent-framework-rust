//! Handlers and clients for HTTP that send nothing.

use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::Error;
use agent_framework_declarative::{
    DefaultHttpRequestHandler, HttpClient, HttpRequestHandler, HttpRequestInfo, HttpRequestResult,
};
use agent_framework_transport::{Body, TransportError};
use bytes::Bytes;
use futures_util::Stream;
use http::{Request, Response};

/// A handler with one answer. A clone is the same handler.
#[derive(Clone)]
pub struct Stub {
    answer: Result<HttpRequestResult, Error>,
    got: Arc<Mutex<Vec<HttpRequestInfo>>>,
}

impl Stub {
    pub fn new(answer: HttpRequestResult) -> Self {
        Self::with(Ok(answer))
    }

    pub fn ok(body: &str) -> Self {
        Self::new(HttpRequestResult::new(200, body))
    }

    pub fn failing(error: Error) -> Self {
        Self::with(Err(error))
    }

    fn with(answer: Result<HttpRequestResult, Error>) -> Self {
        Self {
            answer,
            got: Arc::default(),
        }
    }

    /// The requests so far.
    pub fn got(&self) -> Vec<HttpRequestInfo> {
        self.got.lock().unwrap().clone()
    }

    /// The only request.
    #[track_caller]
    pub fn one(&self) -> HttpRequestInfo {
        let [one] = <[_; 1]>::try_from(self.got()).unwrap();
        one
    }
}

impl HttpRequestHandler for Stub {
    fn send(&self, request: HttpRequestInfo) -> BoxFuture<'_, Result<HttpRequestResult, Error>> {
        self.got.lock().unwrap().push(request);
        let answer = self.answer.clone();
        Box::pin(async move { answer })
    }
}

/// The parts of a body, with a count of what was read and a mark when it is dropped.
#[derive(Clone, Default)]
pub struct Parts {
    parts: Arc<Mutex<Vec<Vec<u8>>>>,
    reads: Arc<AtomicUsize>,
    is_closed: Arc<AtomicBool>,
    never_ends: bool,
}

impl Parts {
    pub fn new(mut parts: Vec<Vec<u8>>) -> Self {
        parts.reverse();
        Self {
            parts: Arc::new(Mutex::new(parts)),
            ..Self::default()
        }
    }

    /// One byte for each part.
    pub fn bytes(body: &[u8]) -> Self {
        Self::new(body.iter().map(|byte| vec![*byte]).collect())
    }

    /// A body whose first part never comes.
    pub fn pending() -> Self {
        Self {
            never_ends: true,
            ..Self::default()
        }
    }

    pub fn reads(&self) -> usize {
        self.reads.load(Ordering::SeqCst)
    }

    pub fn is_closed(&self) -> bool {
        self.is_closed.load(Ordering::SeqCst)
    }
}

/// The stream of [`Parts`]: only it closes the body.
struct Reading(Parts);

impl Drop for Reading {
    fn drop(&mut self) {
        self.0.is_closed.store(true, Ordering::SeqCst);
    }
}

impl Stream for Reading {
    type Item = Result<Bytes, TransportError>;

    fn poll_next(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.reads.fetch_add(1, Ordering::SeqCst);
        if self.0.never_ends {
            return Poll::Pending;
        }
        let part = self.0.parts.lock().unwrap().pop();
        Poll::Ready(part.map(|part| Ok(part.into())))
    }
}

/// An answer with a body in one part.
pub fn answer(status: u16, headers: &[(&str, &str)], body: impl Into<Bytes>) -> Response<Body> {
    with_body(status, headers, Body::full(body))
}

/// An answer whose body the test watches.
pub fn streamed(status: u16, headers: &[(&str, &str)], parts: &Parts) -> Response<Body> {
    with_body(status, headers, Body::stream(Reading(parts.clone())))
}

fn with_body(status: u16, headers: &[(&str, &str)], body: Body) -> Response<Body> {
    let mut answer = Response::builder().status(status);
    for (name, value) in headers {
        answer = answer.header(*name, *value);
    }
    answer.body(body).unwrap()
}

type Rule = dyn Fn(&Request<Bytes>) -> Result<Response<Body>, TransportError> + Send + Sync;

/// A client with a rule for its answers. A clone is the same client.
#[derive(Clone)]
pub struct Web {
    rule: Arc<Rule>,
    got: Arc<Mutex<Vec<Request<Bytes>>>>,
}

impl Web {
    pub fn new(rule: impl Fn(&Request<Bytes>) -> Response<Body> + Send + Sync + 'static) -> Self {
        Self::trying(move |request| Ok(rule(request)))
    }

    pub fn trying(
        rule: impl Fn(&Request<Bytes>) -> Result<Response<Body>, TransportError> + Send + Sync + 'static,
    ) -> Self {
        Self {
            rule: Arc::new(rule),
            got: Arc::default(),
        }
    }

    /// Each answer is `ok`.
    pub fn ok() -> Self {
        Self::new(|_| answer(200, &[], "ok"))
    }

    pub fn got(&self) -> Vec<Request<Bytes>> {
        self.got.lock().unwrap().clone()
    }

    /// The only request.
    #[track_caller]
    pub fn one(&self) -> Request<Bytes> {
        let [one] = <[_; 1]>::try_from(self.got()).unwrap();
        one
    }

    /// Path and query of the only request.
    #[track_caller]
    pub fn target(&self) -> String {
        self.one().uri().path_and_query().unwrap().to_string()
    }

    /// A handler for each server that sends with this client.
    pub fn handler(&self) -> DefaultHttpRequestHandler {
        DefaultHttpRequestHandler::to_any_server().client(self.clone())
    }
}

impl HttpClient for Web {
    fn send(
        &self,
        request: Request<Bytes>,
    ) -> BoxFuture<'_, Result<Response<Body>, TransportError>> {
        let answer = (self.rule)(&request);
        self.got.lock().unwrap().push(request);
        Box::pin(async move { answer })
    }
}

/// A request for `GET`.
pub fn get(url: &str) -> HttpRequestInfo {
    HttpRequestInfo::new("GET", url)
}

/// Pairs of texts.
pub fn pairs(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    let owned = |(name, value): &(&str, &str)| ((*name).to_owned(), (*value).to_owned());
    pairs.iter().map(owned).collect()
}
