//! A service without a network, and what the clients send to it.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_aws::Frame;
use agent_framework_bedrock::BedrockChatClient;
use agent_framework_core::types::{
    ChatResponse, ChatResponseUpdate, Content, JsonMap, Message, Result, Role,
};
use agent_framework_core::{ChatClient, ChatOptions, ChatRequest, Delivery, Environment};
use agent_framework_transport::{
    Body, BoxFuture, Transport, TransportError, TransportRequest, TransportResponse,
};
use futures_util::StreamExt as _;
use http::{HeaderMap, StatusCode};
use percent_encoding::percent_decode_str;
use serde_json::{Value, json};

type Answers = dyn Fn(&TransportRequest) -> TransportResponse + Send + Sync;

/// Writes down each request and answers it.
#[derive(Clone)]
pub struct Service {
    seen: Arc<Mutex<Vec<TransportRequest>>>,
    answers: Arc<Answers>,
    host: Option<&'static str>,
}

impl Service {
    pub fn new(
        answers: impl Fn(&TransportRequest) -> TransportResponse + Send + Sync + 'static,
    ) -> Self {
        Self {
            seen: Arc::default(),
            answers: Arc::new(answers),
            host: None,
        }
    }

    /// Always the same JSON.
    pub fn json(answer: Value) -> Self {
        Self::new(move |_| ok(answer.to_string()))
    }

    /// Always the same events.
    pub fn events(events: Vec<Value>) -> Self {
        Self::new(move |_| ok(body_of(&events)))
    }

    /// A status without success.
    pub fn refusing(status: StatusCode, code: &'static str, message: &str) -> Self {
        let body = json!({"message": message}).to_string();
        Self::new(move |_| {
            let mut headers = HeaderMap::new();
            headers.insert("x-amzn-errortype", code.parse().unwrap());
            TransportResponse::new(status, headers, Body::full(body.clone()))
        })
    }

    pub fn at(mut self, host: &'static str) -> Self {
        self.host = Some(host);
        self
    }

    pub fn requests(&self) -> Vec<TransportRequest> {
        self.seen.lock().unwrap().clone()
    }

    /// The requests as the Python package gives them to its client: the model is a field.
    pub fn calls(&self) -> Vec<Value> {
        self.requests().iter().map(call).collect()
    }
}

fn call(request: &TransportRequest) -> Value {
    let mut parts = request.path.split('/');
    assert_eq!(parts.next(), Some("model"));
    let model = percent_decode_str(parts.next().unwrap())
        .decode_utf8()
        .unwrap();
    let mut body: Value = serde_json::from_slice(&request.body).unwrap();
    body["modelId"] = model.as_ref().into();
    body
}

pub fn ok(body: impl Into<bytes::Bytes>) -> TransportResponse {
    TransportResponse::new(StatusCode::OK, HeaderMap::new(), Body::full(body))
}

/// The body of a stream. An event is `{"name": data}`.
pub fn body_of(events: &[Value]) -> Vec<u8> {
    let frames = events.iter().flat_map(|event| event.as_object().unwrap());
    frames
        .flat_map(|(name, data)| Frame::event(name, data).to_bytes().unwrap())
        .collect()
}

impl Transport for Service {
    fn send(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        let answer = (self.answers)(&request);
        self.seen.lock().unwrap().push(request);
        Box::pin(async { Ok(answer) })
    }

    fn server_address(&self) -> Option<&str> {
        self.host
    }
}

/// The answer that most tests need.
pub fn says_hi() -> Value {
    json!({
        "modelId": "amazon.titan-text",
        "responseId": "resp-123",
        "usage": {"inputTokens": 10, "outputTokens": 5, "totalTokens": 15},
        "output": {
            "completionReason": "end_turn",
            "message": {"id": "msg-1", "role": "assistant", "content": [{"text": "Bedrock says hi"}]},
        },
    })
}

pub fn client_of(service: &Service, model: &str) -> BedrockChatClient {
    let builder = BedrockChatClient::builder().environment(Environment::empty());
    let builder = builder.model(model).region("us-west-2");
    builder.transport(service.clone()).build().unwrap()
}

/// A client that must not send anything.
pub fn client() -> BedrockChatClient {
    client_of(&Service::new(|_| panic!("a request")), "amazon.titan-text")
}

/// Gives up on a test that hangs.
pub async fn in_time<F: Future>(work: F) -> F::Output {
    let limited = tokio::time::timeout(Duration::from_secs(20), work);
    limited.await.expect("the test hangs")
}

pub async fn whole(client: &BedrockChatClient, request: ChatRequest) -> Result<ChatResponse> {
    let request = request.with_delivery(Delivery::Whole);
    in_time(client.respond(request).finish()).await
}

/// All updates of a stream and its answer.
pub async fn streamed(
    client: &BedrockChatClient,
    request: ChatRequest,
) -> Result<(Vec<ChatResponseUpdate>, ChatResponse)> {
    let mut stream = client.respond(request.with_delivery(Delivery::Streamed));
    let mut updates = Vec::new();
    while let Some(update) = in_time(stream.next()).await {
        updates.push(update?);
    }
    Ok((updates, in_time(stream.finish()).await?))
}

/// What a client makes of a whole answer.
pub async fn read(answer: Value) -> Result<ChatResponse> {
    whole(
        &client_of(&Service::json(answer), "amazon.titan-text"),
        hello(),
    )
    .await
}

/// What a client makes of a message with these blocks.
pub async fn read_blocks(blocks: Value) -> Result<Vec<Content>> {
    let answer = json!({"output": {"message": {"role": "assistant", "content": blocks}}});
    Ok(read(answer).await?.messages.remove(0).contents)
}

pub fn hello() -> ChatRequest {
    with(ChatOptions::default())
}

/// One message with these options.
pub fn with(options: ChatOptions) -> ChatRequest {
    ChatRequest::new(vec![Message::user("hello")], options)
}

pub fn of(messages: Vec<Message>) -> ChatRequest {
    ChatRequest::new(messages, ChatOptions::default())
}

/// The fields of the request. Nothing is sent.
pub fn fields(request: &ChatRequest) -> JsonMap {
    client().prepare(request).unwrap().fields
}

/// The messages as the service gets them.
pub fn conversation(messages: Vec<Message>) -> Vec<Value> {
    let fields = fields(&of(messages));
    fields["messages"].as_array().unwrap().clone()
}

pub fn assistant(contents: Vec<Content>) -> Message {
    Message::new(Role::ASSISTANT, contents)
}

pub fn tool_result(id: &str, result: &str) -> Message {
    Message::new(Role::TOOL, vec![Content::function_result(id, result)])
}

pub fn map(value: Value) -> JsonMap {
    match value {
        Value::Object(map) => map,
        other => panic!("{other}"),
    }
}
