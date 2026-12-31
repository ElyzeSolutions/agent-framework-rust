//! Clients without a server, and what the server answers.

use std::time::Duration;

use agent_framework_core::types::{ChatResponse, Message, Result};
use agent_framework_core::{ChatClient, ChatOptions, ChatRequest, Delivery, Tool};
use agent_framework_testkit::{FakeTransport, HttpReply};
use agent_framework_typesafe::{Question, Questions, TypeSafeChatClient};
use serde_json::{Value, json};

pub const URGENT: &str = "urgent";

/// The body of an answer with these answers.
#[expect(
    clippy::needless_pass_by_value,
    reason = "the callers write `json!` in place"
)]
pub fn body(answers: Value) -> Value {
    let usage = json!({"input_tokens": 12, "output_tokens": 4});
    json!({"model": "jev-latest", "usage": usage, "answers": answers})
}

pub fn reply(answers: Value) -> HttpReply {
    HttpReply::json(&body(answers)).with_header("x-typesafe-request-id", "request-123")
}

pub fn usual_reply() -> HttpReply {
    reply(json!({URGENT: noul(0.9)}))
}

pub fn noul(yes: f64) -> Value {
    json!({"type": "noul", "noul": yes})
}

/// The model chose the first label.
pub fn choice(label: &str) -> Value {
    json!({"type": "choice", "choice": label, "confidence": 1.0, "probabilities": {label: 1.0}})
}

pub fn client_of(server: &FakeTransport) -> TypeSafeChatClient {
    let client = TypeSafeChatClient::builder().transport(server.clone());
    client.build().unwrap()
}

pub fn questions() -> Questions {
    Questions::new().with(URGENT, Question::noul("Is this urgent?"))
}

/// Options with the usual question.
pub fn asking() -> ChatOptions {
    ChatOptions {
        response_format: Some(questions().into()),
        ..ChatOptions::default()
    }
}

pub fn with_tool(tool: Tool) -> ChatOptions {
    ChatOptions {
        tools: vec![tool],
        ..asking()
    }
}

/// Runs a future to its end.
pub fn run<F: Future>(future: F) -> F::Output {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    let limited = async { tokio::time::timeout(Duration::from_secs(20), future).await };
    runtime.unwrap().block_on(limited).expect("the test hangs")
}

pub fn request(messages: Vec<Message>, options: ChatOptions) -> ChatRequest {
    ChatRequest::new(messages, options).with_delivery(Delivery::Whole)
}

pub fn send(
    client: &TypeSafeChatClient,
    messages: Vec<Message>,
    options: ChatOptions,
) -> Result<ChatResponse> {
    run(client.respond(request(messages, options)).finish())
}

pub fn hello() -> Vec<Message> {
    vec![Message::user("hello")]
}

/// The answer to `hello` of a server with the usual answer.
pub fn ask(options: ChatOptions) -> Result<ChatResponse> {
    let server = FakeTransport::new().otherwise(usual_reply());
    send(&client_of(&server), hello(), options)
}
