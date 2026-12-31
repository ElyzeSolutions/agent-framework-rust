use agent_framework_core::{ChatOptions, ResponseFormat};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::service::{Server, ask, body, say};

fn options(format: ResponseFormat) -> ChatOptions {
    ChatOptions {
        response_format: Some(format),
        ..ChatOptions::default()
    }
}

/// The form of the request for a form that a program gives as a map.
fn mapped(format: Value) -> Value {
    let format = ResponseFormat::Other(format.as_object().unwrap().clone());
    body(options(format)).unwrap()["response_format"].clone()
}

/// The answer that the test asks for.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct Answer {
    answer: String,
}

#[test]
fn test_response_format_pydantic_model() {
    let server = Server::whole(say(r#"{"answer": "42"}"#));
    let format = ResponseFormat::of::<Answer>();
    let ResponseFormat::JsonSchema(schema) = &format else {
        panic!("a type has a schema");
    };
    let schema = Value::clone(&schema.schema);
    let answer = ask(&server, options(format)).unwrap();
    let sent = &server.bodies()[0]["response_format"];
    assert_eq!(sent["type"], "json_schema");
    assert_eq!(sent["json_schema"]["name"], "Answer");
    assert_eq!(sent["json_schema"]["schema"], schema);
    assert_eq!(schema["properties"]["answer"]["type"], "string");
    assert_eq!(sent["json_schema"]["strict"], true);
    assert_eq!(answer.parse::<Answer>().unwrap().unwrap().answer, "42");
}

#[test]
fn test_response_format_json_object() {
    let format = json!({"type": "json_object"});
    assert_eq!(mapped(format.clone()), format);
}

#[test]
fn test_response_format_json_schema_omits_unset_strict() {
    let section = json!({"name": "answer", "schema": {"type": "object"}});
    let format = json!({"type": "json_schema", "json_schema": section});
    assert_eq!(mapped(format.clone()), format);
}

/// Another word than `json`, or another value, is no form in Rust.
#[test]
fn test_response_format_edge_cases() {
    let json = body(options(ResponseFormat::JsonObject)).unwrap();
    assert_eq!(json["response_format"], json!({"type": "json_object"}));
    let text = body(options(ResponseFormat::Text)).unwrap();
    assert_eq!(text.get("response_format"), None);

    let schema = json!({"type": "object"});
    let section = json!({"name": "Answer", "schema_definition": schema, "strict": false});
    let expected = json!({"name": "Answer", "schema": schema, "strict": false});
    assert_eq!(
        mapped(json!({"type": "json_schema", "json_schema": section})),
        json!({"type": "json_schema", "json_schema": expected})
    );
    let schema = json!({"title": "Answer", "type": "object"});
    let expected = json!({"name": "Answer", "schema": schema, "strict": true});
    assert_eq!(
        mapped(schema),
        json!({"type": "json_schema", "json_schema": expected})
    );
}
