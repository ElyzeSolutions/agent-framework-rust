//! Clients without a service, and what they would send.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_core::types::{
    ChatResponse, ChatResponseUpdate, Content, JsonMap, Message, Result, Role,
};
use agent_framework_core::{ChatClient, ChatOptions, ChatRequest, Delivery, Environment, Tool};
use agent_framework_gemini::{GeminiChatClient, GeminiChatClientBuilder};
use agent_framework_transport::{
    Body, BoxFuture, Transport, TransportError, TransportErrorKind, TransportRequest,
    TransportResponse,
};
use bytes::Bytes;
use futures_util::StreamExt as _;
use http::header::{CONTENT_TYPE, HeaderValue};
use http::{HeaderMap, StatusCode};
use serde_json::{Value, json};

/// One answer of the service.
pub enum Answer {
    /// A body with a status.
    Body(StatusCode, String),
    /// The events of a stream. The error comes after them.
    Events(Vec<Value>, Option<TransportErrorKind>),
    /// No connection.
    Lost,
}

/// A service that writes down each request and gives the answers one after the other. The last one stays.
#[derive(Clone, Default)]
pub struct Service {
    seen: Arc<Mutex<Vec<TransportRequest>>>,
    answers: Arc<Mutex<VecDeque<Answer>>>,
}

impl Service {
    pub fn new(answers: impl IntoIterator<Item = Answer>) -> Self {
        Self {
            seen: Arc::default(),
            answers: Arc::new(Mutex::new(answers.into_iter().collect())),
        }
    }

    /// A service with one whole answer.
    pub fn whole(answer: Value) -> Self {
        Self::new([Answer::Body(StatusCode::OK, answer.to_string())])
    }

    /// A service that refuses.
    pub fn refusing(status: u16, error: Value) -> Self {
        let status = StatusCode::from_u16(status).unwrap();
        Self::new([Answer::Body(status, error.to_string())])
    }

    /// A service with one stream.
    pub fn stream(events: impl IntoIterator<Item = Value>) -> Self {
        Self::new([Answer::Events(events.into_iter().collect(), None)])
    }

    pub fn requests(&self) -> Vec<TransportRequest> {
        self.seen.lock().unwrap().clone()
    }

    /// The only request.
    pub fn request(&self) -> TransportRequest {
        let [request] = <[_; 1]>::try_from(self.requests()).expect("one request");
        request
    }

    /// How many clones of this service live.
    pub fn holders(&self) -> usize {
        Arc::strong_count(&self.seen)
    }

    /// The bodies of all requests.
    pub fn bodies(&self) -> Vec<Value> {
        let requests = self.requests();
        let body = |request: &TransportRequest| serde_json::from_slice(&request.body).unwrap();
        requests.iter().map(body).collect()
    }
}

impl Transport for Service {
    fn send(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        self.seen.lock().unwrap().push(request);
        let next = self.answers.lock().unwrap().pop_front().expect("an answer");
        let answer = |status, body| Ok(TransportResponse::new(status, HeaderMap::new(), body));
        let answer = match next {
            Answer::Body(status, text) => {
                let json = [(CONTENT_TYPE, HeaderValue::from_static("application/json"))];
                let headers = HeaderMap::from_iter(json);
                Ok(TransportResponse::new(status, headers, Body::full(text)))
            }
            Answer::Events(events, error) => {
                let part = |event: Value| Ok(Bytes::from(format!("data: {event}\n\n")));
                let error = error.map(|kind| Err(TransportError::new(kind, "the line broke")));
                let parts: Vec<_> = events.into_iter().map(part).chain(error).collect();
                answer(
                    StatusCode::OK,
                    Body::stream(futures_util::stream::iter(parts)),
                )
            }
            Answer::Lost => Err(TransportError::new(
                TransportErrorKind::Connect,
                "connection reset",
            )),
        };
        Box::pin(async { answer })
    }
}

/// A builder that sees no variable of this machine.
pub fn builder() -> GeminiChatClientBuilder {
    GeminiChatClient::builder().environment(Environment::empty())
}

/// A client of this service with the model `gemini-2.5-flash`.
pub fn client_of(service: &Service) -> GeminiChatClient {
    let builder = builder().model("gemini-2.5-flash");
    builder.transport(service.clone()).build().unwrap()
}

/// A client that must not send anything.
pub fn client() -> GeminiChatClient {
    client_of(&Service::default())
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
pub fn send(client: &GeminiChatClient, request: ChatRequest) -> Result<ChatResponse> {
    run(async { client.respond(request).finish().await })
}

/// Sends a request, and gives all updates and the end.
pub fn updates(
    client: &GeminiChatClient,
    request: ChatRequest,
) -> (Vec<ChatResponseUpdate>, Result<ChatResponse>) {
    run(async {
        let mut stream = client.respond(request);
        let mut updates = Vec::new();
        while let Some(Ok(update)) = stream.next().await {
            updates.push(update);
        }
        (updates, stream.finish().await)
    })
}

pub fn hello(options: ChatOptions) -> ChatRequest {
    ChatRequest::new(vec![Message::user("Hi")], options)
}

pub fn whole(options: ChatOptions) -> ChatRequest {
    hello(options).with_delivery(Delivery::Whole)
}

/// Asks the service with these options and gives the whole answer.
pub fn ask(service: &Service, options: ChatOptions) -> Result<ChatResponse> {
    send(&client_of(service), whole(options))
}

/// The answer of the model to `Hi`, when the service sends this.
pub fn answer_to_hi(answer: Value) -> ChatResponse {
    ask(&Service::whole(answer), ChatOptions::default()).unwrap()
}

/// The updates and the end, when the service sends these events.
pub fn stream_of(
    events: impl IntoIterator<Item = Value>,
) -> (Vec<ChatResponseUpdate>, ChatResponse) {
    let client = client_of(&Service::stream(events));
    let (updates, end) = updates(&client, hello(ChatOptions::default()));
    (updates, end.unwrap())
}

/// An answer with these parts, as Python's tests make it.
pub fn answer(parts: Value) -> Value {
    json!({
        "candidates": [{"content": {"role": "model", "parts": parts}, "finishReason": "STOP"}],
        "modelVersion": "gemini-2.5-flash-001",
        "usageMetadata": {"promptTokenCount": 10, "candidatesTokenCount": 5, "totalTokenCount": 15},
    })
}

/// An event in the middle of a stream.
pub fn middle(parts: Value) -> Value {
    json!({
        "candidates": [{"content": {"role": "model", "parts": parts}}],
        "modelVersion": "gemini-2.5-flash-001",
    })
}

/// The answer with one field changed. `null` removes it.
pub fn with(mut answer: Value, field: &str, value: Value) -> Value {
    let fields = answer.as_object_mut().unwrap();
    if value.is_null() {
        fields.remove(field);
    } else {
        fields.insert(field.to_owned(), value);
    }
    answer
}

/// The body for these messages and options, without sending it.
pub fn body_of(messages: Vec<Message>, options: ChatOptions) -> Value {
    let body = client().prepare(&ChatRequest::new(messages, options));
    body.unwrap().fields.into()
}

/// The body for `Hi` with these options.
pub fn body(options: ChatOptions) -> Value {
    body_of(vec![Message::user("Hi")], options)
}

pub fn config(options: ChatOptions) -> Value {
    body(options)["generationConfig"].clone()
}

/// The parts of one message of the model with these contents.
pub fn parts_by(client: &GeminiChatClient, contents: Vec<Content>) -> Result<Vec<Value>> {
    let request = ChatRequest::new(vec![assistant(contents)], ChatOptions::default());
    let body = client.prepare(&request)?.fields;
    let parts = body["contents"].pointer("/0/parts");
    Ok(parts.map_or_default(|parts| parts.as_array().unwrap().clone()))
}

pub fn parts(contents: Vec<Content>) -> Vec<Value> {
    parts_by(&client(), contents).unwrap()
}

/// What this client reads in an answer with these parts.
pub fn read_by(client: &GeminiChatClient, service: &Service, parts: Value) -> Vec<Content> {
    let text = answer(parts).to_string();
    service
        .answers
        .lock()
        .unwrap()
        .push_back(Answer::Body(StatusCode::OK, text));
    let mut answer = send(client, whole(ChatOptions::default())).unwrap();
    answer.messages.remove(0).contents
}

pub fn read(parts: Value) -> Vec<Content> {
    let service = Service::default();
    read_by(&client_of(&service), &service, parts)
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

/// A function that gives its number back.
pub fn dummy_tool() -> Tool {
    let schema =
        json!({"type": "object", "properties": {"x": {"type": "integer"}}, "required": ["x"]});
    Tool::with_schema("dummy", "Dummy.", schema, |fields: JsonMap, _| async move {
        fields["x"].to_string()
    })
}

pub fn map(value: Value) -> JsonMap {
    match value {
        Value::Object(map) => map,
        other => panic!("{other} is not an object"),
    }
}

pub fn assistant(contents: Vec<Content>) -> Message {
    Message::new(Role::ASSISTANT, contents)
}

pub fn types(contents: &[Content]) -> Vec<&str> {
    contents.iter().map(Content::type_name).collect()
}

/// True when the process says that it used the feature with this number.
pub fn used(feature: u32) -> bool {
    let token = agent_framework_transport::usage::FeatureMask::process().token();
    let mask = token.and_then(|token| u128::from_str_radix(token.strip_prefix("v1.")?, 16).ok());
    mask.unwrap_or_default() >> feature & 1 == 1
}
