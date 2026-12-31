//! The form of the answer.

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{ChatResponse, Message};
use agent_framework_core::{AgentExt as _, ChatOptions, ResponseFormat};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::service::{
    Service, answer, ask, body, body_of, client_of, config, dummy_tool, hello, map, run, send,
};

/// An answer with one text.
#[derive(Debug, Deserialize, schemars::JsonSchema, PartialEq)]
struct Reply {
    text: String,
}

fn typed(format: ResponseFormat) -> ChatOptions {
    ChatOptions {
        response_format: Some(format),
        ..ChatOptions::default()
    }
}

/// The form as Python takes it: a map.
fn mapped(format: Value) -> ChatOptions {
    typed(ResponseFormat::Other(map(format)))
}

fn with_own_schema(mut options: ChatOptions, schema: Value) -> ChatOptions {
    options.extra.insert("response_schema".into(), schema);
    options
}

/// The request asks for JSON with this schema, and the schema arrives as it is.
fn assert_schema(options: ChatOptions, schema: Value) {
    let expected = json!({"responseMimeType": "application/json", "responseJsonSchema": schema});
    assert_eq!(config(options), expected);
}

fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {"answer": {"type": "string", "description": "The answer."}},
        "required": ["answer"],
    })
}

fn only_json() -> Value {
    json!({"responseMimeType": "application/json"})
}

#[test]
fn test_response_format_sets_json_mime_type() {
    let config = config(typed(ResponseFormat::of::<Reply>()));
    assert_eq!(config["responseMimeType"], "application/json");
}

#[test]
fn test_response_format_pydantic_model_sets_response_json_schema() {
    let schema = agent_framework_core::schema_of::<Reply>();
    let schema = agent_framework_core::canonical_schema(schema);
    assert_schema(typed(ResponseFormat::of::<Reply>()), schema);
}

/// The old form of Gemini writes its types in capital letters.
#[test]
fn test_response_schema_option_wins_over_pydantic_response_format() {
    let own = json!({"type": "object", "properties": {"other": {"type": "string"}}});
    let config = config(with_own_schema(typed(ResponseFormat::of::<Reply>()), own));
    let expected = json!({"type": "OBJECT", "properties": {"other": {"type": "STRING"}}});
    assert_eq!(config["responseSchema"], expected);
    assert_eq!(config["responseJsonSchema"], Value::Null);
}

fn answered(options: ChatOptions, text: &str) -> ChatResponse {
    ask(&Service::whole(answer(json!([{"text": text}]))), options).unwrap()
}

#[test]
fn test_response_format_populates_value_on_chat_response() {
    let answer = answered(typed(ResponseFormat::of::<Reply>()), r#"{"text": "hello"}"#);
    let text = "hello".to_owned();
    assert_eq!(answer.parse().unwrap(), Some(Reply { text }));
}

#[test]
fn test_response_format_mapping_populates_value_on_chat_response() {
    let schema = json!({"type": "object", "properties": {"text": {"type": "string"}}});
    let answer = answered(mapped(schema), r#"{"text": "hello"}"#);
    assert_eq!(answer.parse().unwrap(), Some(json!({"text": "hello"})));
}

#[test]
fn test_response_schema_added_to_config() {
    let own = json!({"type": "object", "properties": {"name": {"type": "string"}}});
    let config = config(with_own_schema(ChatOptions::default(), own));
    let expected = json!({
        "responseMimeType": "application/json",
        "responseSchema": {"type": "OBJECT", "properties": {"name": {"type": "STRING"}}},
    });
    assert_eq!(config, expected);
}

#[test]
fn test_response_format_raw_json_schema_added_to_config() {
    assert_schema(mapped(schema()), schema());
}

/// Options of an agent are the way of an agent that a file describes.
#[test]
fn test_agent_default_options_response_format_raw_schema_added_to_config() {
    let service = Service::whole(answer(json!([{"text": r#"{"answer": "hello"}"#}])));
    let agent = ChatAgent::builder(client_of(&service)).options(&mapped(schema()));
    let agent = agent.build().unwrap();
    run(async { agent.run("Hi").await.unwrap() });
    let expected = json!({"responseMimeType": "application/json", "responseJsonSchema": schema()});
    assert_eq!(service.bodies()[0]["generationConfig"], expected);
}

#[test]
fn test_response_format_complex_raw_json_schema_preserved() {
    let citation = json!({
        "type": "object",
        "properties": {"source": {"type": "string"}, "confidence": {"type": "number"}},
        "required": ["source"],
        "additionalProperties": false,
    });
    let schema = json!({
        "type": "object",
        "properties": {
            "answer": {"type": "string"},
            "citations": {"type": "array", "items": citation},
        },
        "required": ["answer"],
        "additionalProperties": false,
    });
    let text = format!("Summarize a long document.\n{}", "context\n".repeat(128));
    let body = body_of(vec![Message::user(text)], mapped(schema.clone()));
    assert_eq!(body["generationConfig"]["responseJsonSchema"], schema);
}

#[test]
fn test_response_format_json_schema_envelope_added_to_config() {
    let section = json!({"name": "Answer", "schema": schema()});
    assert_schema(
        mapped(json!({"type": "json_schema", "json_schema": section})),
        schema(),
    );
}

#[test]
fn test_response_format_format_envelope_added_to_config() {
    let format = json!({"type": "json_schema", "name": "Answer", "schema": schema()});
    assert_schema(mapped(json!({"format": format})), schema());
}

#[test]
fn test_response_format_direct_schema_key_added_to_config() {
    assert_schema(mapped(json!({"schema": schema()})), schema());
}

#[test]
fn test_response_format_json_schema_envelope_preserves_empty_schema() {
    let section = json!({"name": "AnyJson", "schema": {}});
    assert_schema(
        mapped(json!({"type": "json_schema", "json_schema": section})),
        json!({}),
    );
}

#[test]
fn test_response_format_anyof_raw_schema_added_to_config() {
    let schema = json!({"anyOf": [{"type": "string"}, {"type": "number"}]});
    assert_schema(mapped(schema.clone()), schema);
}

#[test]
fn test_response_format_union_type_raw_schema_added_to_config() {
    let schema = json!({"type": ["object", "null"], "properties": {"answer": {"type": "string"}}});
    assert_schema(mapped(schema.clone()), schema);
}

#[test]
fn test_response_format_json_object_does_not_set_schema() {
    assert_eq!(config(mapped(json!({"type": "json_object"}))), only_json());
    assert_eq!(config(typed(ResponseFormat::JsonObject)), only_json());
}

#[test]
fn test_response_format_json_schema_without_inner_schema_does_not_set_schema() {
    let format = json!({"type": "json_schema", "json_schema": {"name": "MissingSchema"}});
    assert_eq!(config(mapped(format)), only_json());
}

#[test]
fn test_response_schema_takes_precedence_over_response_format_schema() {
    let own = json!({"type": "object", "properties": {"id": {"type": "integer"}}});
    let config = config(with_own_schema(mapped(schema()), own));
    let expected = json!({"type": "OBJECT", "properties": {"id": {"type": "INTEGER"}}});
    assert_eq!(config["responseSchema"], expected);
    assert_eq!(config["responseJsonSchema"], Value::Null);
}

#[test]
fn test_response_format_raw_schema_kept_with_tools() {
    let options = ChatOptions {
        tools: vec![dummy_tool()],
        ..mapped(schema())
    };
    let body = body(options);
    assert_eq!(body["generationConfig"]["responseJsonSchema"], schema());
    assert_eq!(body["tools"][0]["functionDeclarations"][0]["name"], "dummy");
}

/// The answer of a stream, and the body of its request.
fn streamed(options: ChatOptions, text: &str) -> (ChatResponse, Value) {
    let service = Service::stream([answer(json!([{"text": text}]))]);
    let answer = send(&client_of(&service), hello(options)).unwrap();
    (answer, service.bodies().remove(0))
}

#[test]
fn test_streaming_response_format_raw_schema_added_to_config() {
    let (_, body) = streamed(mapped(schema()), "{}");
    let expected = json!({"responseMimeType": "application/json", "responseJsonSchema": schema()});
    assert_eq!(body["generationConfig"], expected);
}

#[test]
fn test_streaming_response_format_mapping_populates_final_value() {
    let (answer, _) = streamed(mapped(schema()), r#"{"answer": "hello"}"#);
    assert_eq!(answer.parse().unwrap(), Some(json!({"answer": "hello"})));
}

#[test]
fn test_streaming_response_format_passed_to_build_response_stream() {
    let format = typed(ResponseFormat::of::<Reply>());
    let (answer, _) = streamed(format, r#"{"text": "hello"}"#);
    let text = "hello".to_owned();
    assert_eq!(answer.parse().unwrap(), Some(Reply { text }));
}
