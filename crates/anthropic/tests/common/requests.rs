//! Clients without a service, and what they would send.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_anthropic::client::{
    AnthropicClient, AnthropicClientBuilder, ClaudeApi, Environment,
};
use agent_framework_anthropic::request::RequestBody;
use agent_framework_core::types::{ChatResponse, Content, JsonMap, Message, Result, Role};
use agent_framework_core::{ChatClient, ChatOptions, ChatRequest, Delivery, Tool};
use agent_framework_transport::{
    Body, BoxFuture, Transport, TransportError, TransportRequest, TransportResponse,
};
use http::{HeaderMap, StatusCode};
use serde_json::{Value, json};

pub const MODEL: &str = "claude-3-5-sonnet-20241022";

/// A service that writes down each request and gives the next of its answers. The last one repeats.
#[derive(Clone)]
pub struct Service {
    seen: Arc<Mutex<Vec<TransportRequest>>>,
    answers: Arc<Mutex<VecDeque<(StatusCode, String)>>>,
}

impl Service {
    /// It answers with success and without any text.
    pub fn new() -> Self {
        Self::with(StatusCode::OK, &message(json!([]), "end_turn"))
    }

    pub fn with(status: StatusCode, answer: &Value) -> Self {
        Self::texts([(status, answer.to_string())])
    }

    /// Whole answers, one after the other.
    pub fn answers(answers: impl IntoIterator<Item = Value>) -> Self {
        let answers = answers.into_iter();
        Self::texts(answers.map(|answer| (StatusCode::OK, answer.to_string())))
    }

    /// Streams with these events, one after the other.
    pub fn streams(streams: impl IntoIterator<Item = Vec<Value>>) -> Self {
        let streams = streams.into_iter();
        Self::texts(streams.map(|events| (StatusCode::OK, events_text(&events))))
    }

    pub fn texts(answers: impl IntoIterator<Item = (StatusCode, String)>) -> Self {
        Self {
            seen: Arc::default(),
            answers: Arc::new(Mutex::new(answers.into_iter().collect())),
        }
    }

    /// The requests that arrived.
    pub fn requests(&self) -> Vec<TransportRequest> {
        self.seen.lock().unwrap().clone()
    }

    /// The only request.
    pub fn request(&self) -> TransportRequest {
        let [request] = <[_; 1]>::try_from(self.requests()).expect("one request");
        request
    }

    /// The bodies of all requests.
    pub fn bodies(&self) -> Vec<Value> {
        let requests = self.requests();
        let bodies = requests.iter();
        bodies
            .map(|request| serde_json::from_slice(&request.body).unwrap())
            .collect()
    }
}

impl Transport for Service {
    fn send(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        self.seen.lock().unwrap().push(request);
        let mut answers = self.answers.lock().unwrap();
        let next = if answers.len() > 1 {
            answers.pop_front()
        } else {
            answers.front().cloned()
        };
        let (status, answer) = next.expect("an answer");
        let answer = TransportResponse::new(status, HeaderMap::new(), Body::full(answer));
        Box::pin(async { Ok(answer) })
    }
}

/// A whole answer of the service.
pub fn message(content: Value, stop_reason: &str) -> Value {
    json!({
        "id": "msg_123",
        "type": "message",
        "role": "assistant",
        "model": MODEL,
        "content": content,
        "stop_reason": stop_reason,
        "stop_sequence": null,
        "usage": {"input_tokens": 10, "output_tokens": 5},
    })
}

/// The text of a stream.
pub fn events_text(events: &[Value]) -> String {
    let event = |event: &Value| {
        let name = event["type"].as_str().unwrap_or_default();
        format!("event: {name}\ndata: {event}\n\n")
    };
    events.iter().map(event).collect()
}

/// A builder that sees no variable of this machine.
pub fn builder() -> AnthropicClientBuilder<ClaudeApi> {
    AnthropicClient::builder().environment(Environment::empty())
}

/// A client that must not send anything.
pub fn client() -> AnthropicClient {
    let builder = builder().model(MODEL).api_key("test-api-key-12345");
    builder.build().unwrap()
}

/// A client of this service.
pub fn client_of(service: &Service) -> AnthropicClient {
    let builder = builder().model(MODEL).transport(service.clone());
    builder.build().unwrap()
}

/// Runs a future to its end.
pub fn run<F: Future>(future: F) -> F::Output {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build();
    let limited = async { tokio::time::timeout(Duration::from_secs(20), future).await };
    runtime.unwrap().block_on(limited).expect("the test hangs")
}

/// Sends a request and reads the whole answer.
pub fn send(client: &AnthropicClient, request: ChatRequest) -> Result<ChatResponse> {
    run(async { client.respond(request).finish().await })
}

pub fn hello(options: ChatOptions) -> ChatRequest {
    ChatRequest::new(vec![Message::user("Hello")], options)
}

pub fn whole(request: ChatRequest) -> ChatRequest {
    request.with_delivery(Delivery::Whole)
}

pub fn streamed(request: ChatRequest) -> ChatRequest {
    request.with_delivery(Delivery::Streamed)
}

pub fn prepare(messages: Vec<Message>, options: ChatOptions) -> Result<RequestBody> {
    client().prepare(&ChatRequest::new(messages, options))
}

/// The body of a request with these options and one message.
pub fn body_of(options: ChatOptions) -> Value {
    client()
        .prepare(&hello(options))
        .unwrap()
        .to_json()
        .unwrap()
}

/// Options that Python takes as they are.
pub fn open(extra: Value) -> ChatOptions {
    ChatOptions {
        extra: map(extra),
        ..ChatOptions::default()
    }
}

pub fn with_tools(tools: Vec<Tool>) -> ChatOptions {
    ChatOptions {
        tools,
        ..ChatOptions::default()
    }
}

/// The messages as the service gets them. `before` keeps the first one from being the system, and the test does not see it.
pub fn write(messages: &[Message]) -> Result<Vec<Value>> {
    let mut all = vec![Message::user("before")];
    all.extend_from_slice(messages);
    all.push(Message::user("after"));
    let mut written = prepare(all, ChatOptions::default())?.messages;
    assert_eq!(written.remove(0), user_text("before"));
    assert_eq!(written.pop(), Some(user_text("after")));
    Ok(written)
}

/// One message as the service gets it.
pub fn one(message: Message) -> Value {
    let [written] = <[_; 1]>::try_from(write(&[message]).unwrap()).unwrap();
    written
}

/// The blocks of one message.
pub fn blocks(message: Message) -> Vec<Value> {
    list(&one(message)["content"])
}

pub fn user_text(text: &str) -> Value {
    json!({"role": "user", "content": [{"type": "text", "text": text}]})
}

pub fn list(value: &Value) -> Vec<Value> {
    value.as_array().cloned().unwrap_or_default()
}

pub fn map(value: Value) -> JsonMap {
    match value {
        Value::Object(map) => map,
        other => panic!("{other} is not an object"),
    }
}

/// The value without the first list around it.
pub fn types(blocks: &[Value]) -> Vec<&str> {
    let types = blocks.iter();
    types.map(|it| it["type"].as_str().unwrap()).collect()
}

pub fn assistant(contents: Vec<Content>) -> Message {
    Message::new(Role::ASSISTANT, contents)
}

pub fn tool_message(contents: Vec<Content>) -> Message {
    Message::new(Role::TOOL, contents)
}

/// What comes back after a program saved it and read it again.
pub fn saved(message: &Message) -> Message {
    serde_json::from_value(serde_json::to_value(message).unwrap()).unwrap()
}

/// The tools as the service gets them.
pub fn written_tools(tools: Vec<Tool>) -> Vec<Value> {
    list(&body_of(with_tools(tools))["tools"])
}

/// The only tool as the service gets it.
pub fn written_tool(tool: impl Into<Tool>) -> Value {
    let [tool] = <[_; 1]>::try_from(written_tools(vec![tool.into()])).unwrap();
    tool
}

/// The MCP servers as the service gets them.
pub fn written_servers(tool: impl Into<Tool>) -> Vec<Value> {
    list(&body_of(with_tools(vec![tool.into()]))["mcp_servers"])
}
