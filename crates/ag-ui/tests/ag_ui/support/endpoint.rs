//! Requests to an endpoint, without a network.

use std::pin::Pin;
use std::sync::Arc;

use agent_framework_ag_ui::{
    Endpoint, EndpointBuilder, Event, EventSource, EventStream, Frames, RequestFacts, RunInput,
};
use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, Emitter};
use agent_framework_testkit::in_time;
use bytes::Bytes;
use futures_util::StreamExt as _;
use http::{HeaderMap, Request, Response, StatusCode};
use serde_json::{Value, json};

use super::values::object;

/// `_DEFAULT_AUTHORIZATION_SCOPE`
pub const SCOPE: &str = "test-single-user";

/// An endpoint whose callers all have this scope.
pub fn open_to(source: impl EventSource + 'static, scope: &'static str) -> EndpointBuilder {
    Endpoint::builder(source).scope(move |_| async move { Ok(RequestFacts::scoped(scope)) })
}

/// `add_agent_framework_fastapi_endpoint(app, agent)`
pub fn endpoint(source: impl EventSource + 'static) -> Endpoint {
    open_to(source, SCOPE).build().expect("an endpoint")
}

/// The scope of a request is `state.scope`. No real program can do that.
pub fn open_to_state(source: impl EventSource + 'static) -> EndpointBuilder {
    Endpoint::builder(source).scope(|caller| async move {
        let scope = caller
            .input
            .state
            .as_ref()
            .map(|state| state["scope"].clone());
        Ok(RequestFacts::scoped(scope.unwrap().as_str().unwrap()))
    })
}

/// The answer of an endpoint.
#[derive(Debug)]
pub struct Answered {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub text: String,
}

impl Answered {
    /// `_decode_sse_events(response)`
    pub fn events(&self) -> Value {
        assert_eq!(self.status, StatusCode::OK, "{}", self.text);
        let data = self
            .text
            .lines()
            .filter_map(|line| line.strip_prefix("data: "));
        data.map(|json| serde_json::from_str::<Value>(json).expect("an event"))
            .collect()
    }

    pub fn header(&self, name: &str) -> &str {
        self.headers[name].to_str().unwrap()
    }

    pub fn json(&self) -> Value {
        serde_json::from_str(&self.text).expect("JSON")
    }
}

pub fn request(body: impl Into<Bytes>) -> Request<Bytes> {
    let request = Request::post("/").header("content-type", "application/json");
    request.body(body.into()).expect("a request")
}

/// `client.post("/", json=body)`
pub async fn send(endpoint: &Endpoint, body: &Value) -> Answered {
    send_raw(endpoint, request(body.to_string())).await
}

pub async fn send_raw(endpoint: &Endpoint, request: Request<Bytes>) -> Answered {
    in_time(async { read_all(endpoint.handle(request).await).await }).await
}

pub async fn read_all(response: Response<Frames>) -> Answered {
    let (parts, mut frames) = response.into_parts();
    let mut text = Vec::new();
    while let Some(frame) = frames.next().await {
        text.extend_from_slice(&frame);
    }
    Answered {
        status: parts.status,
        headers: parts.headers,
        text: String::from_utf8(text).expect("text"),
    }
}

/// The events of a request that must be taken.
pub async fn ask_endpoint(endpoint: &Endpoint, body: &Value) -> Value {
    send(endpoint, body).await.events()
}

/// `_post_until_sse_event_then_disconnect`
pub async fn send_until(endpoint: &Endpoint, body: &Value, event_type: &str) {
    let wanted = json!(event_type).to_string();
    in_time(async {
        let mut frames = endpoint.handle(request(body.to_string())).await.into_body();
        while let Some(frame) = frames.next().await {
            if String::from_utf8_lossy(&frame).contains(&wanted) {
                return;
            }
        }
        panic!("no event {event_type}");
    })
    .await;
}

type Act = dyn Fn(RunInput, Emitter<Event>) -> BoxFuture<'static, Result<()>> + Send + Sync;

/// A runner that does what a test says.
#[derive(Clone)]
pub struct Playing(Arc<Act>);

impl Playing {
    pub fn new<F>(act: impl Fn(RunInput, Emitter<Event>) -> F + Send + Sync + 'static) -> Self
    where
        F: Future<Output = Result<()>> + Send + 'static,
    {
        Self(Arc::new(move |input, out| -> Pin<Box<_>> {
            Box::pin(act(input, out))
        }))
    }
}

impl EventSource for Playing {
    fn run(&self, input: RunInput, _: RequestFacts) -> EventStream {
        let act = Arc::clone(&self.0);
        EventStream::generate(move |out| act(input, out))
    }

    fn has_snapshots(&self) -> bool {
        false
    }
}

/// An event from its JSON.
pub fn event(json: &Value) -> Event {
    Event::from_json(object(json)).expect("an event")
}

/// `RunStartedEvent` or `RunFinishedEvent` with the ids of the request.
pub fn bookend(name: &str, input: &RunInput) -> Event {
    event(&json!({"type": name, "runId": input.run_id, "threadId": input.thread_id}))
}
