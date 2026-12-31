//! The client: servers with prepared events, and what the caller sees.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_framework_ag_ui::{AgUiChatClient, AgUiConnection, Endpoint, RunCall};
use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{AgentResponse, ChatResponse, JsonMap, Result};
use agent_framework_core::{
    Agent as _, BoxFuture, ChatClient as _, ChatOptions, ChatRequest, ChatStream, Delivery,
    MiddlewareSet, RunRequest, from_fn,
};
use agent_framework_testkit::{FakeTransport, HttpReply, in_time};
use agent_framework_transport::{
    Body, Transport, TransportError, TransportErrorKind, TransportRequest, TransportResponse,
};
use bytes::Bytes;
use futures_util::{Stream, StreamExt as _, stream};
use http::{HeaderMap, StatusCode};
use serde_json::{Value, json};
use tokio::sync::Semaphore;

use super::endpoint::request;
use super::messages::{as_json, messages};
use super::values::items;

pub const ENDPOINT: &str = "https://agui.example.test/run";

/// The events as a body.
pub fn wire(events: &Value) -> String {
    let lines: Vec<_> = items(events)
        .map(|event| {
            format!(
                "data: {event}

"
            )
        })
        .collect();
    lines.concat()
}

/// An answer with these events.
pub fn sends(events: &Value) -> HttpReply {
    HttpReply::status(StatusCode::OK, wire(events)).with_header("content-type", "text/event-stream")
}

/// A server that gives these events for each request.
pub fn server(events: &Value) -> FakeTransport {
    FakeTransport::new().otherwise(sends(events))
}

/// `AGUIChatClient(endpoint=.., http_client=..)`
pub fn client(transport: impl Transport + 'static) -> AgUiChatClient {
    let client = AgUiChatClient::builder(ENDPOINT).transport(transport);
    client.build().expect("a client")
}

/// These events between the start and the end of a run.
pub fn in_events(events: &[Value]) -> Value {
    let ids = json!({"threadId": "thread_1", "runId": "run_1"});
    let bookend = |name: &str| {
        let mut event = ids.clone();
        event["type"] = name.into();
        event
    };
    let mut all = vec![bookend("RUN_STARTED")];
    all.extend_from_slice(events);
    all.push(bookend("RUN_FINISHED"));
    all.into()
}

/// The three events of a message.
pub fn said_as(id: &str, text: &str) -> [Value; 3] {
    [
        json!({"type": "TEXT_MESSAGE_START", "messageId": id, "role": "assistant"}),
        json!({"type": "TEXT_MESSAGE_CONTENT", "messageId": id, "delta": text}),
        json!({"type": "TEXT_MESSAGE_END", "messageId": id}),
    ]
}

/// `{"messages": .., "properties": ..}`: a stored answer leaves its open properties out, but a test reads them.
fn answer_json(messages: impl serde::Serialize, properties: &JsonMap) -> Value {
    json!({"messages": as_json(messages), "properties": properties})
}

pub fn chat_answer(response: &ChatResponse) -> Value {
    answer_json(&response.messages, &response.additional_properties)
}

fn agent_answer(response: &AgentResponse) -> Value {
    answer_json(&response.messages, &response.additional_properties)
}

/// `[(message.message_id, message.text) for message in response.messages]`
pub fn texts_by_id(answer: &Value) -> Value {
    let texts = items(&answer["messages"]).map(|message| {
        let texts = items(&message["contents"]).filter_map(|content| content["text"].as_str());
        json!([message["message_id"], texts.collect::<String>()])
    });
    texts.collect()
}

/// Who asks: a program, or an agent with the client as its model.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Caller {
    Client,
    Agent,
}

pub const CALLERS: [Caller; 2] = [Caller::Client, Caller::Agent];

type Change = Arc<dyn Fn(ChatStream) -> ChatStream + Send + Sync>;

/// One question to a client.
#[derive(Clone)]
pub struct Question {
    pub client: AgUiChatClient,
    pub messages: Value,
    pub options: ChatOptions,
    pub delivery: Delivery,
    change: Change,
}

/// `messages = [Message(role="user", contents=["Question"])]`
pub fn asks(client: &AgUiChatClient) -> Question {
    Question {
        client: client.clone(),
        messages: json!([{"role": "user", "contents": ["Question"]}]),
        options: ChatOptions::default(),
        delivery: Delivery::Streamed,
        change: Arc::new(|stream| stream),
    }
}

impl Question {
    pub fn messages(mut self, messages: Value) -> Self {
        self.messages = messages;
        self
    }

    pub fn options(mut self, options: ChatOptions) -> Self {
        self.options = options;
        self
    }

    pub fn whole(mut self) -> Self {
        self.delivery = Delivery::Whole;
        self
    }

    /// A middleware for the answer.
    pub fn change(
        mut self,
        change: impl Fn(ChatStream) -> ChatStream + Send + Sync + 'static,
    ) -> Self {
        self.change = Arc::new(change);
        self
    }

    /// The answer of the client alone. Nobody runs a tool.
    pub fn stream(&self) -> ChatStream {
        let request = ChatRequest::new(messages(&self.messages), self.options.clone());
        (self.change)(self.client.respond(request.with_delivery(self.delivery)))
    }

    /// The updates and the answer as JSON.
    pub async fn ask(&self, caller: Caller) -> Result<(Value, Value)> {
        in_time(async {
            let mut updates = Vec::new();
            if caller == Caller::Client {
                let mut stream = self.stream();
                while let Some(update) = stream.next().await {
                    updates.push(as_json(update?));
                }
                return Ok((updates.into(), chat_answer(&stream.finish().await?)));
            }
            let mut stream = self.agent().respond(self.run_request());
            while let Some(update) = stream.next().await {
                updates.push(as_json(update?));
            }
            Ok((updates.into(), agent_answer(&stream.finish().await?)))
        })
        .await
    }

    pub fn agent(&self) -> ChatAgent {
        let change = Arc::clone(&self.change);
        let middleware = MiddlewareSet::new().with_chat(from_fn(
            move |context: &mut agent_framework_core::ChatContext, next| {
                let change = Arc::clone(&change);
                Box::pin(async move {
                    next.run(context).await?;
                    context.change_reply(|reply| change(reply));
                    Ok(())
                })
            },
        ));
        let agent = ChatAgent::builder(self.client.clone()).middleware(middleware);
        agent.build().expect("an agent")
    }

    pub fn run_request(&self) -> RunRequest {
        let mut request = RunRequest::new(messages(&self.messages));
        request.options = self.options.clone();
        request.delivery = self.delivery;
        request
    }
}

/// `service.post_run(..)`: the events, or the error.
pub async fn post(service: &AgUiConnection, call: &RunCall) -> Result<Vec<Value>> {
    in_time(async {
        let mut events = Vec::new();
        let mut stream = service.post(call);
        while let Some(event) = stream.next().await {
            events.push(Value::Object(event?));
        }
        Ok(events)
    })
    .await
}

/// `_GatedSSEStream`: a body that gives one event, and holds the next one back until [`Gated::release`].
#[derive(Clone)]
pub struct Gated(Arc<GatedParts>);

struct GatedParts {
    status: StatusCode,
    first: String,
    gate: Semaphore,
    waiting: Semaphore,
    fails: AtomicBool,
    parts: AtomicUsize,
    is_open: Mutex<Option<std::sync::Weak<()>>>,
}

impl Gated {
    pub fn new() -> Self {
        Self::with_status(StatusCode::OK)
    }

    pub fn with_status(status: StatusCode) -> Self {
        let first = json!([{"type": "TEXT_MESSAGE_CONTENT", "messageId": "m1", "delta": "first"}]);
        Self(Arc::new(GatedParts {
            status,
            first: wire(&first),
            gate: Semaphore::new(0),
            waiting: Semaphore::new(0),
            fails: AtomicBool::new(false),
            parts: AtomicUsize::new(0),
            is_open: Mutex::default(),
        }))
    }

    /// The body goes on, or it breaks.
    pub fn release(&self, breaks: bool) {
        self.0.fails.store(breaks, Ordering::Release);
        self.0.gate.add_permits(1);
    }

    /// Waits until somebody asks for the second part.
    pub async fn waiting(&self) {
        in_time(self.0.waiting.acquire()).await.unwrap().forget();
    }

    /// How many parts of the body somebody read.
    pub fn parts(&self) -> usize {
        self.0.parts.load(Ordering::Acquire)
    }

    /// Does somebody still hold the body?
    pub fn is_open(&self) -> bool {
        let body = self.0.is_open.lock().unwrap();
        body.as_ref().is_some_and(|body| body.strong_count() > 0)
    }

    fn body(&self) -> impl Stream<Item = Result<Bytes, TransportError>> + Send + 'static {
        let alive = Arc::new(());
        *self.0.is_open.lock().unwrap() = Some(Arc::downgrade(&alive));
        let parts = Arc::clone(&self.0);
        stream::unfold(0, move |index| {
            // The body lives as long as this closure.
            let (parts, _alive) = (Arc::clone(&parts), Arc::clone(&alive));
            async move {
                if index == 0 {
                    parts.parts.fetch_add(1, Ordering::AcqRel);
                    return Some((Ok(Bytes::from(parts.first.clone())), 1));
                }
                if index == 2 {
                    return None;
                }
                parts.waiting.add_permits(1);
                parts.gate.acquire().await.unwrap().forget();
                parts.parts.fetch_add(1, Ordering::AcqRel);
                if parts.fails.load(Ordering::Acquire) {
                    let kind = TransportErrorKind::Interrupted;
                    return Some((Err(TransportError::new(kind, "the body broke")), 2));
                }
                Some((
                    Ok(Bytes::from_static(b"data: {\"type\":\"RUN_FINISHED\"}\n\n")),
                    2,
                ))
            }
        })
    }
}

impl Transport for Gated {
    fn send(
        &self,
        _: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        let body = Body::stream(self.body());
        let answer = TransportResponse::new(self.0.status, HeaderMap::new(), body);
        Box::pin(std::future::ready(Ok(answer)))
    }
}

/// `httpx.ASGITransport(app=app)`: the client talks to this endpoint, without a network.
pub struct Direct(pub Endpoint);

impl Transport for Direct {
    fn send(
        &self,
        sent: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        Box::pin(async move {
            let (parts, frames) = self.0.handle(request(sent.body)).await.into_parts();
            let body = Body::stream(frames.map(Ok));
            Ok(TransportResponse::new(parts.status, parts.headers, body))
        })
    }
}
