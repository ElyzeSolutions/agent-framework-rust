//! The form of the answer.

use agent_framework_core::types::ErrorKind;
use agent_framework_core::{ChatOptions, Instructions, ResponseFormat, Tool};
use serde_json::{Value, json};

use crate::service::{client, fields, map, with};

fn options(format: Value) -> ChatOptions {
    ChatOptions {
        response_format: Some(ResponseFormat::Other(map(format))),
        ..ChatOptions::default()
    }
}

fn sent(format: Value) -> Value {
    let fields = fields(&with(options(format)));
    fields["outputConfig"]["textFormat"]["structure"]["jsonSchema"].clone()
}

fn schema(schema: Value) -> Value {
    let sent = sent(json!({"schema": schema}));
    serde_json::from_str(sent["schema"].as_str().unwrap()).unwrap()
}

/// Only a schema gets the line about other fields. A field of the program or a default value can look like one.
#[test]
fn only_schemas_are_closed() {
    let given = json!({
        "type": "object",
        "properties": {
            "type": {"type": "string"},
            "properties": {"type": ["object", "null"], "default": {"type": "object"}},
            "open": {"type": "object", "additionalProperties": {"properties": {}}},
            "list": {"type": "array", "items": {"anyOf": [{"type": "object"}, {"type": "null"}]}},
        },
        "required": ["type"],
    });
    let closed = json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "type": {"type": "string"},
            "properties": {
                "type": ["object", "null"],
                "additionalProperties": false,
                "default": {"type": "object"},
            },
            "open": {
                "type": "object",
                "additionalProperties": {"properties": {}, "additionalProperties": false},
            },
            "list": {"type": "array", "items": {"anyOf": [
                {"type": "object", "additionalProperties": false},
                {"type": "null"},
            ]}},
        },
        "required": ["type"],
    });
    assert_eq!(schema(given), closed);
}

#[test]
fn a_name_has_only_letters_that_the_service_takes() {
    let name = |name: Value| sent(json!({"name": name, "schema": {}}))["name"].clone();
    assert_eq!(name(json!("Page<Item, é>")), "Page_Item____");
    assert_eq!(name(json!("a".repeat(100))), "a".repeat(64));
    assert_eq!(name(json!("")), "output_schema");
    assert_eq!(name(Value::Null), "output_schema");
}

#[test]
fn a_schema_can_be_text_or_stand_alone() {
    let text = sent(json!({"schema": "{\"type\":\"object\"}", "description": "A form"}));
    let closed = json!({"type": "object", "additionalProperties": false});
    let schema: Value = serde_json::from_str(text["schema"].as_str().unwrap()).unwrap();
    assert_eq!(schema, closed);
    assert_eq!(text["description"], "A form");
    let alone = sent(json!({"title": "Report", "type": "object"}));
    assert_eq!(alone["name"], "Report");
}

#[test]
fn a_form_that_the_service_does_not_have_is_an_error() {
    let mut json_only = options(json!({}));
    json_only.response_format = Some(ResponseFormat::JsonObject);
    let wrong = [
        json_only,
        options(json!({"schema": "{cut"})),
        options(json!({"json_schema": 5})),
    ];
    for options in wrong {
        let error = client().prepare(&with(options)).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
    }
}

#[test]
fn a_tool_without_a_description_has_none() {
    let tool = Tool::declaration("ping", " ", json!(null));
    let options = ChatOptions {
        tools: vec![tool],
        ..ChatOptions::default()
    };
    let schema = json!({"json": {"type": "object", "properties": {}}});
    let expected = json!([{"toolSpec": {"name": "ping", "inputSchema": schema}}]);
    assert_eq!(fields(&with(options))["toolConfig"]["tools"], expected);
}

#[test]
fn instructions_can_have_parts_of_the_service() {
    let point = json!({"cachePoint": {"type": "default"}});
    let parts = vec![
        json!("one"),
        json!({"type": "text", "text": "two"}),
        point.clone(),
    ];
    let options = ChatOptions {
        instructions: Some(Instructions::Parts(parts)),
        ..ChatOptions::default()
    };
    let expected = json!([{"text": "one"}, {"text": "two"}, point]);
    assert_eq!(fields(&with(options))["system"], expected);
}
