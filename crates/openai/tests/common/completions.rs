//! Clients of the Chat Completions API without a service.

use agent_framework_core::types::{
    ChatResponse, ChatResponseUpdate, Content, Message, Result, Role,
};
use agent_framework_core::{ChatClient as _, ChatOptions, ChatRequest, Tool};
use agent_framework_openai::client::Environment;
use agent_framework_openai::completions::{
    CompletionDialect, OpenAiChatCompletionClient, OpenAiChatCompletionClientBuilder,
};
use futures_util::StreamExt as _;
use http::StatusCode;
use serde_json::{Value, json};

use crate::answers::{Read, set};
use crate::requests::{Service, hello, list, open, run, whole, with_tools};

/// A builder that sees no variable of this machine.
pub fn builder() -> OpenAiChatCompletionClientBuilder {
    OpenAiChatCompletionClient::builder().environment(Environment::empty())
}

/// A client that must not send anything.
pub fn client() -> OpenAiChatCompletionClient {
    let builder = builder().model("test-model").api_key("test-key");
    builder.build().unwrap()
}

/// A client of this service.
pub fn client_of(service: &Service) -> OpenAiChatCompletionClient {
    let builder = builder().model("test-model").transport(service.clone());
    builder.build().unwrap()
}

/// A client that must not send anything, for a service with differences.
pub fn client_with(dialect: impl CompletionDialect + 'static) -> OpenAiChatCompletionClient {
    let builder = builder().model("test-model").api_key("test-key");
    builder.dialect(dialect).build().unwrap()
}

/// Sends a request and reads the whole answer.
pub fn send(client: &OpenAiChatCompletionClient, request: ChatRequest) -> Result<ChatResponse> {
    run(async { client.respond(request).finish().await })
}

/// The messages of a request as the service gets them.
pub fn written(client: &OpenAiChatCompletionClient, messages: &[Message]) -> Vec<Value> {
    // One more message at the end lets a test see that all others are left out.
    let mut messages = messages.to_vec();
    messages.push(Message::user("the end"));
    let request = ChatRequest::new(messages, ChatOptions::default());
    let mut messages = client.prepare(&request).unwrap().messages;
    assert_eq!(messages.pop().unwrap()["content"], "the end");
    messages
}

/// What one message becomes.
pub fn write(message: Message) -> Vec<Value> {
    written(&client(), &[message])
}

pub fn write_one(message: Message) -> Value {
    let [message] = <[_; 1]>::try_from(write(message)).unwrap();
    message
}

/// One content of a person as a part of a message. `None` when it is left out.
pub fn part(content: Content) -> Option<Value> {
    let message = write(Message::new(Role::USER, vec![content]));
    let [message] = <[_; 1]>::try_from(message).ok()?;
    match &message["content"] {
        Value::Array(parts) => parts.first().cloned(),
        text => Some(json!({"type": "text", "text": text})),
    }
}

/// The body of a request with these options and one message.
pub fn body_of(options: ChatOptions) -> Value {
    let body = client().prepare(&hello(options)).unwrap();
    body.to_json().unwrap()
}

/// The body of a request with these open options and one message.
pub fn body(options: Value) -> Value {
    body_of(open(options))
}

/// The tools as the service gets them.
pub fn tools(tools: Vec<Tool>) -> Vec<Value> {
    list(&body_of(with_tools(tools))["tools"])
}

/// An answer with one choice.
pub fn completion(message: Value) -> Value {
    json!({
        "id": "test-response",
        "object": "chat.completion",
        "created": 1_234_567_890,
        "model": "gpt-4o",
        "choices": [{"index": 0, "message": message, "finish_reason": "stop"}],
    })
}

pub fn read_with(dialect: impl CompletionDialect + 'static, body: &Value) -> Result<ChatResponse> {
    let service = Service::with(StatusCode::OK, body);
    let builder = builder().model("test-model").transport(service);
    let client = builder.dialect(dialect).build().unwrap();
    send(&client, whole(hello(ChatOptions::default())))
}

pub fn read(body: &Value) -> Result<ChatResponse> {
    read_with(agent_framework_openai::request::OpenAi, body)
}

/// The only message of a whole answer.
pub fn message(message: Value) -> Message {
    let answer = read(&completion(message)).unwrap();
    let [message] = <[_; 1]>::try_from(answer.messages).unwrap();
    message
}

/// One piece of an answer.
pub fn chunk(fields: Value) -> Value {
    let mut chunk = json!({
        "id": "test-chunk",
        "object": "chat.completion.chunk",
        "created": 1_234_567_890,
        "model": "gpt-4o",
        "choices": [],
    });
    set(&mut chunk, fields);
    chunk
}

/// One piece of the first choice.
pub fn delta(delta: Value) -> Value {
    choice(json!({"delta": delta, "finish_reason": null}))
}

pub fn choice(fields: Value) -> Value {
    let mut choice = json!({"index": 0});
    set(&mut choice, fields);
    chunk(json!({"choices": [choice]}))
}

/// The body of a stream with its last mark.
pub fn events(chunks: &[Value]) -> String {
    let events = chunks.iter().map(|chunk| format!("data: {chunk}\n\n"));
    events.chain(["data: [DONE]\n\n".to_owned()]).collect()
}

/// Sends a request to a service that streams this body.
pub fn stream_with(dialect: impl CompletionDialect + 'static, body: String) -> Read {
    let service = Service::with_text(StatusCode::OK, body);
    let builder = builder().model("test-model").transport(service);
    stream_of(&builder.dialect(dialect).build().unwrap())
}

pub fn stream_of(client: &OpenAiChatCompletionClient) -> Read {
    run(async {
        let mut stream = client.respond(hello(ChatOptions::default()));
        let mut updates = Vec::new();
        while let Some(Ok(update)) = stream.next().await {
            updates.push(update);
        }
        let end = stream.finish().await;
        Read { updates, end }
    })
}

/// Reads these pieces as one answer.
pub fn stream(chunks: &[Value]) -> Read {
    stream_with(agent_framework_openai::request::OpenAi, events(chunks))
}

/// The update of one piece.
pub fn update(chunk: Value) -> ChatResponseUpdate {
    let read = stream(&[chunk]);
    read.end.unwrap();
    let [update] = <[_; 1]>::try_from(read.updates).unwrap();
    update
}
