use agent_framework_core::ChatOptions;
use agent_framework_core::types::{ErrorKind, JsonMap};
use agent_framework_openai::client::{Environment, OpenAiChatClient};
use http::StatusCode;
use serde_json::{Value, json};

use crate::answers::{body, delta, with};
use crate::foundry::{client_of, read, send};
use crate::requests::{Service, hello, open, whole};

fn refusal(code: &str, message: &str) -> Service {
    let error = json!({"error": {"code": code, "message": message}});
    Service::with(StatusCode::BAD_REQUEST, &error)
}

fn stored(schema: Value) -> ChatOptions {
    open(json!({"response_format": schema, "store": true}))
}

fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {"location": {"type": "string"}, "weather": {"type": ["string", "null"]}},
    })
}

#[test]
fn test_content_filter_exception() {
    let service = refusal("content_filter", "Content filter error");
    let error = send(&client_of(&service), hello(ChatOptions::default())).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientContentFilter);
    assert!(error.message().contains("content error"), "{error}");
}

#[test]
fn test_bad_request_error_non_content_filter() {
    let service = refusal("invalid_request", "Invalid request");
    let error = send(&client_of(&service), hello(stored(schema()))).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClient);
    let text = "failed to complete the prompt";
    assert!(error.message().contains(text), "{error}");
}

#[test]
fn test_response_format_parse_path() {
    let service = Service::with(StatusCode::OK, &with(json!({"id": "parsed_response_123"})));
    let answer = send(&client_of(&service), whole(hello(stored(schema())))).unwrap();
    assert_eq!(answer.response_id.as_deref(), Some("parsed_response_123"));
    assert_eq!(
        answer.conversation_id.as_deref(),
        Some("parsed_response_123")
    );
    assert_eq!(answer.model.as_deref(), Some("test-model"));
}

#[test]
fn test_response_format_parse_path_with_conversation_id() {
    let conversation = json!({"id": "conversation_456"});
    let body = with(json!({"id": "parsed_response_123", "conversation": conversation}));
    let service = Service::with(StatusCode::OK, &body);
    let answer = send(&client_of(&service), whole(hello(stored(schema())))).unwrap();
    assert_eq!(answer.response_id.as_deref(), Some("parsed_response_123"));
    assert_eq!(answer.conversation_id.as_deref(), Some("conversation_456"));
    assert_eq!(answer.model.as_deref(), Some("test-model"));
}

#[test]
fn test_response_format_dict_parse_path() {
    let text = r#"{"answer": "Parsed"}"#;
    let part = json!({"type": "output_text", "text": text, "annotations": [], "logprobs": null});
    let output = json!([{"type": "message", "content": [part]}]);
    let body = with(json!({"id": "response_123", "output": output}));
    let service = Service::with(StatusCode::OK, &body);
    let format = json!({"type": "object", "properties": {"answer": {"type": "string"}}});
    let options = open(json!({"response_format": format}));
    let answer = send(&client_of(&service), whole(hello(options))).unwrap();
    assert_eq!(answer.response_id.as_deref(), Some("response_123"));
    let value: JsonMap = answer.parse().unwrap().unwrap();
    assert_eq!(value["answer"], "Parsed");
    assert_eq!(service.body()["text"]["format"]["type"], "json_schema");
}

/// An event that is not special for Foundry gives the same update as the client of `OpenAI`.
#[test]
fn test_parse_chunk_delegates_non_oauth_events_to_super() {
    let events = [
        delta("output_text", "msg_1", "Hello"),
        json!({"type": "response.completed", "response": {"id": "r", "status": "completed"}}),
    ];
    let service = Service::with(StatusCode::OK, &json!(body(&events)));
    let own = read(&client_of(&service), hello(ChatOptions::default()));
    let plain = OpenAiChatClient::builder().environment(Environment::empty());
    let plain = plain.model("test-model").transport(service).build();
    let plain = read(&plain.unwrap(), hello(ChatOptions::default()));
    assert_eq!(own.updates.len(), 2);
    assert_eq!(own.updates, plain.updates);
    assert_eq!(own.updates[0].text(), "Hello");
}
