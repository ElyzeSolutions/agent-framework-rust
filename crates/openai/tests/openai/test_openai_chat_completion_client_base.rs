//! `packages/openai/tests/openai/test_openai_chat_completion_client_base.py`.

use agent_framework_core::types::{ErrorKind, Message};
use agent_framework_core::{ChatOptions, ChatRequest, ResponseFormat};
use http::StatusCode;
use serde_json::{Value, json};

use crate::answers::{Read, set};
use crate::completions::{chunk, client_of, delta, events, read, send, stream_of, update};
use crate::requests::{Service, open, whole};

fn hello(options: ChatOptions) -> ChatRequest {
    ChatRequest::new(vec![Message::user("hello world")], options)
}

fn answer(created: i64) -> Value {
    json!({
        "id": "test_id",
        "choices": [{
            "index": 0,
            "message": {"content": "test", "role": "assistant"},
            "finish_reason": "stop",
        }],
        "created": created,
        "model": "test",
        "object": "chat.completion",
    })
}

/// The last piece of an answer.
fn piece(created: i64) -> Value {
    let delta = json!({"content": "test", "role": "assistant"});
    chunk(json!({
        "id": "test_id",
        "created": created,
        "model": "test",
        "choices": [{"index": 0, "delta": delta, "finish_reason": "stop"}],
    }))
}

/// Asks for a whole answer, and gives the only body that the service got.
fn body_of(options: ChatOptions) -> Value {
    let service = Service::with(StatusCode::OK, &answer(0));
    let request = whole(hello(options));
    let answer = send(&client_of(&service), request).unwrap();
    assert_eq!(answer.text(), "test");
    service.body()
}

fn expected() -> Value {
    json!({
        "model": "test-model",
        "stream": false,
        "messages": [{"role": "user", "content": "hello world"}],
    })
}

#[test]
fn test_cmc() {
    assert_eq!(body_of(ChatOptions::default()), expected());
}

#[test]
fn test_cmc_chat_options() {
    assert_eq!(body_of(open(json!({}))), expected());
}

/// The answer changes nothing in the messages of the program.
#[test]
fn test_cmc_no_fcc_in_response() {
    let service = Service::with(StatusCode::OK, &answer(0));
    let request = whole(hello(ChatOptions::default()));
    let kept = request.clone();
    send(&client_of(&service), request).unwrap();
    assert_eq!(service.body(), expected());
    assert_eq!(kept.messages.entries()[0].message.text(), "hello world");
}

#[derive(schemars::JsonSchema)]
#[expect(dead_code, reason = "only its schema is needed")]
struct Test {
    name: String,
}

fn structured() -> ChatOptions {
    ChatOptions {
        response_format: Some(ResponseFormat::of::<Test>()),
        ..ChatOptions::default()
    }
}

fn assert_structured(body: &Value) {
    let format = &body["response_format"];
    assert_eq!(format["type"], "json_schema");
    assert_eq!(format["json_schema"]["name"], "Test");
    let schema = &format["json_schema"]["schema"];
    assert_eq!(schema["properties"]["name"]["type"], "string");
    assert_eq!(schema["additionalProperties"], false);
}

#[test]
fn test_cmc_structured_output_no_fcc() {
    assert_structured(&body_of(structured()));
}

/// Asks for a stream of these pieces, and gives the updates and the only body that the service got.
fn stream(pieces: &[Value]) -> (Read, Value) {
    let service = Service::with_text(StatusCode::OK, events(pieces));
    let read = stream_of(&client_of(&service));
    assert_eq!(read.answer().text(), "test");
    (read, service.body())
}

fn expected_stream() -> Value {
    let mut expected = expected();
    let fields = json!({
        "stream": true,
        "stream_options": {"include_usage": true},
        "messages": [{"role": "user", "content": "Hello"}],
    });
    set(&mut expected, fields);
    expected
}

#[test]
fn test_scmc_chat_options() {
    let (read, body) = stream(&[piece(0)]);
    assert_eq!(read.updates.len(), 1);
    for update in read.updates {
        assert_eq!(update.message_id.as_deref(), Some("test_id"));
        assert_eq!(update.response_id.as_deref(), Some("test_id"));
    }
    assert_eq!(body, expected_stream());
}

#[test]
fn test_cmc_general_exception() {
    let refused = json!({"error": {"message": "no"}});
    let service = Service::with(StatusCode::INTERNAL_SERVER_ERROR, &refused);
    let error = send(&client_of(&service), hello(ChatOptions::default()));
    assert_eq!(error.unwrap_err().kind(), ErrorKind::ChatClient);
}

#[test]
fn test_cmc_additional_properties() {
    let mut expected = expected();
    expected["reasoning_effort"] = "low".into();
    assert_eq!(body_of(open(json!({"reasoning_effort": "low"}))), expected);
}

/// A piece without a choice says nothing, so no update comes from it.
fn empty() -> Value {
    chunk(json!({"id": "test_id", "created": 0, "model": "test"}))
}

#[test]
fn test_get_streaming() {
    let (read, body) = stream(&[empty(), piece(0)]);
    assert_eq!(read.updates.len(), 1);
    assert_eq!(body, expected_stream());
}

/// Python has the same test two times.
#[test]
fn test_get_streaming_singular() {
    let (read, body) = stream(&[empty(), empty(), piece(0)]);
    assert_eq!(read.updates.len(), 1);
    assert_eq!(body, expected_stream());
}

#[test]
fn test_get_streaming_structured_output_no_fcc() {
    let service = Service::with_text(StatusCode::OK, events(&[empty(), piece(0)]));
    let answer = send(&client_of(&service), hello(structured())).unwrap();
    assert_eq!(answer.text(), "test");
    assert_structured(&service.body());
}

#[test]
fn test_get_streaming_no_fcc_in_response() {
    let (_, body) = stream(&[delta(json!({"content": ""})), piece(0)]);
    assert_eq!(body, expected_stream());
}

/// Seconds since 1970, and the same moment as a text.
const MOMENT: (i64, &str) = (1_733_011_890, "2024-12-01T00:11:30.000000Z");

#[test]
fn test_chat_response_created_at_uses_utc() {
    let response = read(&answer(MOMENT.0)).unwrap();
    assert_eq!(response.created_at.as_deref(), Some(MOMENT.1));
}

#[test]
fn test_chat_response_update_created_at_uses_utc() {
    let update = update(piece(MOMENT.0));
    assert_eq!(update.created_at.as_deref(), Some(MOMENT.1));
}
