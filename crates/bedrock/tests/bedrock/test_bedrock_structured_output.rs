use agent_framework_bedrock::response::ServiceError;
use agent_framework_core::types::ErrorKind;
use agent_framework_core::{ChatOptions, ResponseFormat};
use http::StatusCode;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::service::{Service, client_of, fields, map, streamed, whole, with};

const HAIKU: &str = "us.anthropic.claude-haiku-4-5-v1:0";

#[derive(Debug, PartialEq, Deserialize, JsonSchema)]
struct WeatherReport {
    city: String,
    temperature: f64,
    summary: String,
}

#[derive(JsonSchema)]
#[expect(dead_code, reason = "only its schema counts")]
struct NestedAddress {
    street: String,
    city: String,
    zip_code: String,
}

#[derive(JsonSchema)]
#[expect(dead_code, reason = "only its schema counts")]
struct Person {
    name: String,
    age: i64,
    address: NestedAddress,
}

fn options(format: ResponseFormat) -> ChatOptions {
    ChatOptions {
        max_tokens: Some(100),
        response_format: Some(format),
        ..ChatOptions::default()
    }
}

fn output_config(format: ResponseFormat) -> Value {
    fields(&with(options(format)))["outputConfig"].clone()
}

/// The part with the name and the schema.
fn json_schema(format: ResponseFormat) -> Value {
    output_config(format)["textFormat"]["structure"]["jsonSchema"].clone()
}

/// The schema, which is a text for the service.
fn schema(format: ResponseFormat) -> Value {
    serde_json::from_str(json_schema(format)["schema"].as_str().unwrap()).unwrap()
}

fn answer(text: &str) -> Value {
    json!({
        "modelId": HAIKU,
        "responseId": "resp-structured",
        "usage": {"inputTokens": 10, "outputTokens": 20, "totalTokens": 30},
        "output": {
            "completionReason": "end_turn",
            "message": {"id": "msg-structured", "role": "assistant", "content": [{"text": text}]},
        },
    })
}

#[test]
fn test_prepare_output_config_correct_wire_shape() {
    let config = output_config(ResponseFormat::of::<WeatherReport>());
    assert_eq!(config["textFormat"]["type"], "json_schema");
    let schema = &config["textFormat"]["structure"]["jsonSchema"];
    assert_eq!(schema["name"], "WeatherReport");
    assert!(schema.get("schema").is_some());
}

#[test]
fn test_prepare_output_config_schema_is_json_string() {
    let schema = schema(ResponseFormat::of::<WeatherReport>());
    assert_eq!(schema["type"], "object");
}

#[test]
fn test_additional_properties_false_set_recursively() {
    let schema = schema(ResponseFormat::of::<Person>());
    assert_eq!(schema["additionalProperties"], false);
    let nested = &schema["$defs"]["NestedAddress"];
    assert_eq!(nested["additionalProperties"], false);
}

#[test]
fn test_no_output_config_when_response_format_none() {
    let options = ChatOptions {
        max_tokens: Some(100),
        ..ChatOptions::default()
    };
    assert!(!fields(&with(options)).contains_key("outputConfig"));
}

#[tokio::test]
async fn test_chat_response_value_populated() {
    let text = r#"{"city": "Seattle", "temperature": 72.5, "summary": "Sunny and warm"}"#;
    let service = Service::json(answer(text));
    let request = with(options(ResponseFormat::of::<WeatherReport>()));
    let response = whole(&client_of(&service, HAIKU), request).await.unwrap();
    assert_eq!(response.text(), text);
    let expected = WeatherReport {
        city: "Seattle".into(),
        temperature: 72.5,
        summary: "Sunny and warm".into(),
    };
    assert_eq!(response.parse().unwrap(), Some(expected));
    let calls = service.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0]["outputConfig"]["textFormat"]["type"],
        "json_schema"
    );
}

#[test]
fn test_dict_schema_response_format() {
    let format = json!({"json_schema": {
        "name": "weather_output",
        "schema": {
            "type": "object",
            "properties": {"city": {"type": "string"}, "temp": {"type": "number"}},
        },
    }});
    let format = ResponseFormat::Other(map(format));
    assert_eq!(json_schema(format.clone())["name"], "weather_output");
    let schema = schema(format);
    assert_eq!(schema["type"], "object");
    assert!(schema["properties"].get("city").is_some());
}

/// Text is what the service gives without any form.
#[test]
fn test_prepare_output_config_none_returns_none() {
    let options = options(ResponseFormat::Text);
    assert!(!fields(&with(options)).contains_key("outputConfig"));
}

#[tokio::test]
async fn test_chat_response_value_populated_streaming() {
    let text = r#"{"city": "Portland", "temperature": 68.0, "summary": "Cloudy"}"#;
    let service = Service::events(vec![
        json!({"contentBlockDelta": {"delta": {"text": text}, "contentBlockIndex": 0}}),
        json!({"messageStop": {"stopReason": "end_turn"}}),
    ]);
    let request = with(options(ResponseFormat::of::<WeatherReport>()));
    let (_, response) = streamed(&client_of(&service, HAIKU), request)
        .await
        .unwrap();
    let report: WeatherReport = response.parse().unwrap().unwrap();
    assert_eq!(report.city, "Portland");
    let calls = service.calls();
    assert_eq!(calls.len(), 1);
    assert!(calls[0].get("outputConfig").is_some());
}

#[tokio::test]
async fn test_unsupported_model_validation_exception() {
    let status = StatusCode::BAD_REQUEST;
    let service = Service::refusing(status, "ValidationException", "Invalid field outputConfig");
    let request = with(options(ResponseFormat::of::<WeatherReport>()));
    let error = whole(&client_of(&service, "us.anthropic.claude-v2"), request).await;
    let error = error.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    let text = error.message();
    assert!(text.contains("does not support structured output via outputConfig.textFormat"));
    assert!(text.contains("Check the model's Bedrock Converse outputConfig/textFormat support."));
}

#[test]
fn test_shape_b_dict_schema_wire_format() {
    let format = json!({
        "name": "weather_output",
        "schema": {
            "type": "object",
            "properties": {"city": {"type": "string"}, "temperature": {"type": "number"}},
        },
    });
    let format = ResponseFormat::Other(map(format));
    let config = output_config(format.clone());
    assert_eq!(config["textFormat"]["type"], "json_schema");
    assert_eq!(json_schema(format.clone())["name"], "weather_output");
    assert_eq!(schema(format)["additionalProperties"], false);
}

#[test]
fn test_dict_schema_not_mutated() {
    let original = json!({"json_schema": {
        "name": "test",
        "schema": {"type": "object", "properties": {"a": {"type": "string"}}},
    }});
    let request = with(options(ResponseFormat::Other(map(original.clone()))));
    fields(&request);
    let format = request.options.response_format;
    assert_eq!(format, Some(ResponseFormat::Other(map(original))));
}

#[tokio::test]
async fn test_non_outputconfig_validation_exception_propagates() {
    let status = StatusCode::BAD_REQUEST;
    let service = Service::refusing(status, "ValidationException", "Invalid message format");
    let options = ChatOptions {
        max_tokens: Some(100),
        ..ChatOptions::default()
    };
    let error = whole(&client_of(&service, HAIKU), with(options)).await;
    let error = error.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClient);
    let cause = error.downcast_ref::<ServiceError>().unwrap();
    assert_eq!(cause.code.as_deref(), Some("ValidationException"));
    assert_eq!(cause.message.as_deref(), Some("Invalid message format"));
}
