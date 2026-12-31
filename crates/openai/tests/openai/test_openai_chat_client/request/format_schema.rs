//! An answer that follows a JSON schema.

use agent_framework_core::types::ErrorKind;
use serde_json::{Value, json};

use super::format::format;
use crate::requests::{client, hello, open};

fn named(section: &Value) -> Value {
    format(&json!({"type": "json_schema", "json_schema": section}))
}

#[test]
fn test_response_format_json_schema_no_name_uses_title() {
    let schema = json!({"title": "MyTitle", "type": "object", "properties": {}});
    assert_eq!(named(&json!({"schema": schema}))["name"], "MyTitle");
}

#[test]
fn test_response_format_json_schema_with_strict() {
    let section = json!({"name": "StrictSchema", "schema": {"type": "object"}, "strict": true});
    assert_eq!(named(&section)["strict"], true);
}

#[test]
fn test_response_format_json_schema_with_description() {
    let format = named(&json!({
        "name": "DescribedSchema",
        "schema": {"type": "object"},
        "description": "A test schema",
    }));
    assert_eq!(format["description"], "A test schema");
}

#[test]
fn test_response_format_json_schema_missing_schema() {
    let format = json!({"type": "json_schema", "json_schema": {"name": "NoSchema"}});
    let request = hello(open(json!({"response_format": format})));
    let error = client().prepare(&request).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
    let reason = "json_schema response_format requires a schema";
    assert!(error.message().contains(reason), "{error}");
}

#[test]
fn test_response_format_raw_json_schema_with_properties() {
    let format = format(&json!({
        "type": "object",
        "properties": {"x": {"type": "string"}},
        "title": "MyOutput",
    }));
    assert_eq!(format["type"], "json_schema");
    assert_eq!(format["name"], "MyOutput");
    assert_eq!(format["strict"], true);
    assert_eq!(format["schema"]["additionalProperties"], false);
    assert!(format["schema"].get("title").is_none());
}

#[test]
fn test_response_format_raw_json_schema_no_title() {
    let format = format(&json!({"type": "object", "properties": {"x": {"type": "string"}}}));
    assert_eq!(format["name"], "response");
}

#[test]
fn test_response_format_raw_json_schema_preserves_additional_properties() {
    let format = format(&json!({
        "type": "object",
        "properties": {"x": {"type": "string"}},
        "additionalProperties": true,
    }));
    assert_eq!(format["schema"]["additionalProperties"], true);
}

#[test]
fn test_response_format_raw_json_schema_non_object_type() {
    let format = format(&json!({"type": "array", "items": {"type": "string"}}));
    assert!(format["schema"].get("additionalProperties").is_none());
}

#[test]
fn test_response_format_raw_json_schema_with_anyof() {
    let format = format(&json!({"anyOf": [{"type": "string"}, {"type": "number"}]}));
    assert_eq!(format["type"], "json_schema");
}
