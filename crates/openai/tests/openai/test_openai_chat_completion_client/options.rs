//! Options that become fields of the request.

use agent_framework_core::types::{ErrorKind, Message};
use agent_framework_core::{ChatOptions, ChatRequest, Instructions};
use serde_json::{Value, json};

use crate::completions::{body, body_of, builder, client, completion, read};
use crate::requests::hello;

/// Python takes the model away from a ready client. Here a client of another service can be without a model.
#[test]
fn test_prepare_options_without_model() {
    let builder = builder().other_service("test", "http://localhost:1/v1");
    let client = builder.build().unwrap();
    let error = client.prepare(&hello(ChatOptions::default())).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(
        error.message().contains("model must be a non-empty string"),
        "{error}"
    );
}

#[test]
fn test_prepare_options_without_messages() {
    let request = ChatRequest::new(Vec::<Message>::new(), ChatOptions::default());
    let error = client().prepare(&request).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
    assert!(error.message().contains("Messages are required"), "{error}");
}

const RULES: &str = "You are a helpful assistant.";

fn with_instructions(messages: Vec<Message>) -> Vec<Value> {
    let options = ChatOptions {
        instructions: Some(Instructions::Text(RULES.into())),
        ..ChatOptions::default()
    };
    let request = ChatRequest::new(messages, options);
    client().prepare(&request).unwrap().messages
}

#[test]
fn test_prepare_options_with_instructions() {
    let expected = [
        json!({"role": "system", "content": RULES}),
        json!({"role": "user", "content": "Hello"}),
    ];
    assert_eq!(with_instructions(vec![Message::user("Hello")]), expected);
}

#[test]
fn test_prepare_options_with_instructions_no_duplicate() {
    let messages = vec![Message::system(RULES), Message::user("Hello")];
    let expected = [
        json!({"role": "system", "content": RULES}),
        json!({"role": "user", "content": "Hello"}),
    ];
    assert_eq!(with_instructions(messages), expected);
}

fn format(format: &Value) -> Value {
    body(json!({"response_format": format}))["response_format"].clone()
}

#[test]
fn test_response_format_dict_passthrough() {
    let own = json!({
        "type": "json_schema",
        "json_schema": {"name": "Test", "schema": {"type": "object"}},
    });
    assert_eq!(format(&own), own);
}

#[test]
fn test_response_format_raw_schema_dict_is_wrapped() {
    let schema = json!({
        "type": "object",
        "properties": {"word": {"type": "string"}},
        "required": ["word"],
    });
    let mut strict = schema.clone();
    strict["additionalProperties"] = false.into();
    let expected = json!({
        "type": "json_schema",
        "json_schema": {"name": "response", "schema": strict, "strict": true},
    });
    assert_eq!(format(&schema), expected);
}

#[test]
fn test_response_format_raw_schema_title_becomes_name() {
    let properties = json!({"word": {"type": "string"}});
    let format = format(&json!({"type": "object", "title": "Word", "properties": properties}));
    assert_eq!(format["json_schema"]["name"], "Word");
    assert!(format["json_schema"]["schema"].get("title").is_none());
}

#[test]
fn test_response_format_json_object_dict_passthrough() {
    let object = json!({"type": "json_object"});
    assert_eq!(format(&object), object);
}

#[test]
fn test_prepare_options_removes_parallel_tool_calls_when_no_tools() {
    let options = ChatOptions {
        allow_multiple_tool_calls: Some(true),
        ..ChatOptions::default()
    };
    assert!(body_of(options).get("parallel_tool_calls").is_none());
}

#[test]
fn test_prepare_options_forwards_verbosity() {
    assert_eq!(body(json!({"verbosity": "low"}))["verbosity"], "low");
}

#[test]
fn test_prepare_options_excludes_conversation_id() {
    let options = ChatOptions {
        conversation_id: Some("12345".into()),
        temperature: Some(0.7),
        ..ChatOptions::default()
    };
    let body = body_of(options);
    assert!(body.get("conversation_id").is_none());
    assert_eq!(body["temperature"], 0.7);
}

#[test]
fn test_prepare_options_prompt_cache_options_passthrough() {
    let cache = json!({"mode": "explicit", "ttl": "30m"});
    let body = body(json!({"model": "test-model", "prompt_cache_options": cache}));
    assert_eq!(body["prompt_cache_options"], cache);
}

/// Python puts the value into the answer. Here the program says which type it wants to read.
#[test]
fn test_parse_response_with_dict_response_format() {
    let body = completion(json!({"role": "assistant", "content": r#"{"answer": "Hello"}"#}));
    let value: Value = read(&body).unwrap().parse().unwrap().unwrap();
    assert_eq!(value["answer"], "Hello");
}
