//! Clients without a service, and what they would send.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_core::transcript::{Entry, MessageList};
use agent_framework_core::types::{ChatResponse, Content, JsonMap, Message, Result, Role};
use agent_framework_core::{ChatClient, ChatOptions, ChatRequest, Delivery, Tool};
use agent_framework_openai::client::{Environment, OpenAiChatClient, OpenAiChatClientBuilder};
use agent_framework_transport::{
    Body, BoxFuture, Transport, TransportError, TransportRequest, TransportResponse,
};
use http::{HeaderMap, StatusCode};
use serde_json::{Value, json};

/// An input without items.
pub const NOTHING: [Value; 0] = [];

/// A service that writes down each request and gives the same answer to each.
#[derive(Clone)]
pub struct Service {
    seen: Arc<Mutex<Vec<TransportRequest>>>,
    status: StatusCode,
    answer: String,
}

impl Service {
    /// It answers with success and without any text.
    pub fn new() -> Self {
        Self::with(
            StatusCode::OK,
            &json!({
                "id": "resp_test",
                "object": "response",
                "created_at": 0,
                "model": "test-model",
                "status": "completed",
                "output": [],
            }),
        )
    }

    pub fn with(status: StatusCode, answer: &Value) -> Self {
        Self::with_text(status, answer.to_string())
    }

    /// It answers with this text, for example the events of a stream.
    pub fn with_text(status: StatusCode, answer: String) -> Self {
        Self {
            seen: Arc::default(),
            status,
            answer,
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

    /// The body of the only request.
    pub fn body(&self) -> Value {
        serde_json::from_slice(&self.request().body).unwrap()
    }
}

impl Transport for Service {
    fn send(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        self.seen.lock().unwrap().push(request);
        let body = Body::full(self.answer.clone());
        let answer = TransportResponse::new(self.status, HeaderMap::new(), body);
        Box::pin(async { Ok(answer) })
    }
}

/// A builder that sees no variable of this machine.
pub fn builder() -> OpenAiChatClientBuilder {
    OpenAiChatClient::builder().environment(Environment::empty())
}

/// A client that must not send anything.
pub fn client() -> OpenAiChatClient {
    let builder = builder().model("test-model").api_key("test-key");
    builder.build().unwrap()
}

/// A client of this service.
pub fn client_of(service: &Service) -> OpenAiChatClient {
    let builder = builder().model("test-model").transport(service.clone());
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
pub fn send(client: &OpenAiChatClient, request: ChatRequest) -> Result<ChatResponse> {
    run(async { client.respond(request).finish().await })
}

pub fn hello(options: ChatOptions) -> ChatRequest {
    ChatRequest::new(vec![Message::user("Hello")], options)
}

pub fn whole(request: ChatRequest) -> ChatRequest {
    request.with_delivery(Delivery::Whole)
}

/// The body of a request, without sending it.
pub fn body(request: &ChatRequest) -> Value {
    client().prepare(request).unwrap().to_json().unwrap()
}

/// The body of a request with these options and one message.
pub fn body_of(options: ChatOptions) -> Value {
    body(&hello(options))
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

/// The tools as the service gets them.
pub fn tools(tools: Vec<Tool>) -> Vec<Value> {
    list(&body_of(with_tools(tools))["tools"])
}

/// One tool as the service gets it.
pub fn one_tool(tool: impl Into<Tool>) -> Value {
    let [tool] = <[_; 1]>::try_from(tools(vec![tool.into()])).unwrap();
    tool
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

/// Continues the conversation that the service stores.
pub fn stored() -> ChatOptions {
    ChatOptions {
        conversation_id: Some("resp_before".into()),
        ..ChatOptions::default()
    }
}

/// What a request writes for these messages. One more message at the end lets a test see that all others are left out.
pub fn write(messages: &[Message], options: ChatOptions) -> Result<Vec<Value>> {
    let mut messages = messages.to_vec();
    messages.push(Message::user("the end"));
    let request = ChatRequest::new(messages, options);
    let mut input = client().prepare(&request)?.input;
    assert_eq!(input.pop().unwrap()["content"][0]["text"], "the end");
    Ok(input)
}

/// The input of a request that brings the whole conversation.
pub fn stateless(messages: &[Message]) -> Vec<Value> {
    write(messages, ChatOptions::default()).unwrap()
}

/// The input of a request that continues a stored conversation.
pub fn continued(messages: &[Message]) -> Vec<Value> {
    write(messages, stored()).unwrap()
}

/// One content as a part of a message, or as an item when it is not part of a message. `None` when it is left out.
pub fn part(role: Role, content: Content) -> Option<Value> {
    let mut input = stateless(&[Message::new(role, vec![content])]);
    let item = input.pop()?;
    assert!(input.is_empty(), "{input:?} {item}");
    if item["type"] != "message" {
        return Some(item);
    }
    let [part] = <[_; 1]>::try_from(list(&item["content"])).unwrap();
    Some(part)
}

pub fn types(items: &[Value]) -> Vec<&str> {
    items
        .iter()
        .map(|it| it["type"].as_str().unwrap())
        .collect()
}

/// The items of one type.
pub fn only<'a>(items: &'a [Value], kind: &str) -> Vec<&'a Value> {
    items.iter().filter(|it| it["type"] == kind).collect()
}

pub fn assistant(contents: Vec<Content>) -> Message {
    Message::new(Role::ASSISTANT, contents)
}

pub fn user(contents: Vec<Content>) -> Message {
    Message::new(Role::USER, contents)
}

/// A list with entries that have an origin or marks.
pub fn entries(entries: impl IntoIterator<Item = Entry>) -> MessageList {
    let mut list = MessageList::default();
    list.entries_mut().extend(entries);
    list
}
