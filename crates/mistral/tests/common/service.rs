//! Clients without a server, and what they would send.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_core::types::{
    ChatResponse, ChatResponseUpdate, Content, JsonMap, Message, Result, Role,
};
use agent_framework_core::{ChatClient, ChatOptions, ChatRequest, Delivery, Environment, Tool};
use agent_framework_mistral::{MistralChatClient, MistralChatClientBuilder};
use agent_framework_transport::{
    Body, BoxFuture, Transport, TransportError, TransportErrorKind, TransportRequest,
    TransportResponse,
};
use bytes::Bytes;
use futures_util::StreamExt as _;
use http::header::{CONTENT_TYPE, HeaderValue};
use http::{HeaderMap, StatusCode};
use serde_json::{Value, json};

/// One answer of the server.
pub enum Answer {
    /// A body with a status.
    Body(StatusCode, String),
    /// Parts of a body, however they are cut. The error comes after them.
    Parts(Vec<String>, Option<TransportErrorKind>),
    /// No connection.
    Lost(&'static str),
}

/// A server that writes down each request and gives the answers one after the other.
#[derive(Clone, Default)]
pub struct Server {
    seen: Arc<Mutex<Vec<TransportRequest>>>,
    answers: Arc<Mutex<VecDeque<Answer>>>,
}

impl Server {
    pub fn new(answers: impl IntoIterator<Item = Answer>) -> Self {
        Self {
            seen: Arc::default(),
            answers: Arc::new(Mutex::new(answers.into_iter().collect())),
        }
    }

    /// A server with one whole answer.
    pub fn whole(answer: Value) -> Self {
        Self::new([whole_answer(answer)])
    }

    /// A server with one stream.
    pub fn stream(events: impl IntoIterator<Item = Value>) -> Self {
        Self::new([stream_answer(events)])
    }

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
        let body = |request: &TransportRequest| serde_json::from_slice(&request.body).unwrap();
        requests.iter().map(body).collect()
    }
}

impl Transport for Server {
    fn send(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        self.seen.lock().unwrap().push(request);
        let next = self.answers.lock().unwrap().pop_front().expect("an answer");
        let answer = |status, body| Ok(TransportResponse::new(status, HeaderMap::new(), body));
        let answer = match next {
            Answer::Body(status, text) => {
                let json = HeaderValue::from_static("application/json");
                let headers = HeaderMap::from_iter([(CONTENT_TYPE, json)]);
                Ok(TransportResponse::new(status, headers, Body::full(text)))
            }
            Answer::Parts(parts, error) => {
                let error = error.map(|kind| Err(TransportError::new(kind, "the line broke")));
                let parts = parts.into_iter().map(|part| Ok(Bytes::from(part)));
                let parts: Vec<_> = parts.chain(error).collect();
                answer(
                    StatusCode::OK,
                    Body::stream(futures_util::stream::iter(parts)),
                )
            }
            Answer::Lost(text) => Err(TransportError::new(TransportErrorKind::Connect, text)),
        };
        Box::pin(async { answer })
    }
}

pub fn whole_answer(answer: Value) -> Answer {
    Answer::Body(StatusCode::OK, answer.to_string())
}

pub fn stream_answer(events: impl IntoIterator<Item = Value>) -> Answer {
    let events = events.into_iter().map(|event| format!("data: {event}\n\n"));
    let end = "data: [DONE]\n\n".to_owned();
    Answer::Parts(events.chain([end]).collect(), None)
}

/// A client that reads nothing from the process.
pub fn builder() -> MistralChatClientBuilder {
    let builder = MistralChatClient::builder().environment(Environment::empty());
    builder.model("mistral-small-latest")
}

/// A client of this server.
pub fn client_of(server: &Server) -> MistralChatClient {
    builder().transport(server.clone()).build().unwrap()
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
pub fn send(client: &MistralChatClient, request: ChatRequest) -> Result<ChatResponse> {
    run(async { client.respond(request).finish().await })
}

/// Sends a request, and gives all updates and the end.
pub fn updates(
    client: &MistralChatClient,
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
    ChatRequest::new(vec![Message::user("hi")], options)
}

/// The whole answer to `hi`.
pub fn ask(server: &Server, options: ChatOptions) -> Result<ChatResponse> {
    send(
        &client_of(server),
        hello(options).with_delivery(Delivery::Whole),
    )
}

/// The updates and the end, when the server sends these events.
pub fn stream_of(
    events: impl IntoIterator<Item = Value>,
) -> (Vec<ChatResponseUpdate>, ChatResponse) {
    let client = client_of(&Server::stream(events));
    let (updates, end) = updates(&client, hello(ChatOptions::default()));
    (updates, end.unwrap())
}

/// The body for these messages and options, without sending it.
pub fn prepare(messages: Vec<Message>, options: ChatOptions) -> Result<Value> {
    let client = client_of(&Server::default());
    client
        .prepare(&ChatRequest::new(messages, options))
        .map(Value::from)
}

/// The messages as the server gets them.
pub fn messages(messages: Vec<Message>) -> Vec<Value> {
    let body = prepare(messages, ChatOptions::default()).unwrap();
    body["messages"].as_array().unwrap().clone()
}

/// The body for `hi` with these options.
pub fn body(options: ChatOptions) -> Result<Value> {
    prepare(vec![Message::user("hi")], options)
}

/// An answer with this message and this reason.
pub fn answer(message: Value, reason: &str) -> Value {
    let choice = json!({"index": 0, "finish_reason": reason, "message": message});
    let usage = json!({"prompt_tokens": 5, "completion_tokens": 7, "total_tokens": 12});
    json!({
        "id": "resp-id",
        "object": "chat.completion",
        "model": "mistral-small-latest",
        "created": 1_722_249_600,
        "usage": usage,
        "choices": [choice],
    })
}

/// An answer with this text.
pub fn say(text: &str) -> Value {
    answer(json!({"role": "assistant", "content": text}), "stop")
}

/// An event of a stream.
pub fn event(delta: Value, reason: Option<&str>) -> Value {
    json!({
        "id": "chunk-id",
        "model": "mistral-small-latest",
        "created": 1_722_249_600,
        "usage": null,
        "choices": [{"index": 0, "finish_reason": reason, "delta": delta}],
    })
}

/// The same answer with another field.
pub fn with(mut answer: Value, field: &str, value: Value) -> Value {
    answer[field] = value;
    answer
}

/// A call as Mistral writes it, or a piece of one.
pub fn call(name: &str, arguments: Value, id: Option<&str>, index: Option<u32>) -> Value {
    let function = json!({"name": name, "arguments": arguments});
    let mut call = json!({"type": "function", "function": function});
    if let Some(id) = id {
        call["id"] = id.into();
    }
    if let Some(index) = index {
        call["index"] = index.into();
    }
    call
}

/// The tool of Python's tests.
pub fn get_weather() -> Tool {
    let schema = json!({
        "type": "object", "properties": {"location": {"type": "string"}}, "required": ["location"],
    });
    let sunny = |arguments: JsonMap, _| async move {
        format!("sunny in {}", arguments["location"].as_str().unwrap())
    };
    Tool::with_schema("get_weather", "Get the weather.", schema, sunny)
}

pub fn with_tools(tools: Vec<Tool>) -> ChatOptions {
    ChatOptions {
        tools,
        ..ChatOptions::default()
    }
}

/// Options that Python takes as they are.
pub fn open(extra: Value) -> ChatOptions {
    match extra {
        Value::Object(extra) => ChatOptions {
            extra,
            ..ChatOptions::default()
        },
        other => panic!("{other} is not an object"),
    }
}

pub fn assistant(contents: Vec<Content>) -> Message {
    Message::new(Role::ASSISTANT, contents)
}

/// True when the process says that it used the feature with this number.
pub fn used(feature: u32) -> bool {
    let token = agent_framework_transport::usage::FeatureMask::process().token();
    let mask = token.and_then(|token| u128::from_str_radix(token.strip_prefix("v1.")?, 16).ok());
    mask.unwrap_or_default() >> feature & 1 == 1
}
