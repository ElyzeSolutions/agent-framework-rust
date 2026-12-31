//! `AIJsonUtilitiesTests.cs`, for the schemas of typed answers.

use agent_framework_core::{ChatOptions, ResponseFormat};
use serde_json::{Value, json};

use crate::requests::body_of;

/// The schema as the service gets it.
fn sent(schema: Value) -> Value {
    let body = body_of(ChatOptions {
        response_format: Some(ResponseFormat::schema("answer", schema)),
        ..ChatOptions::default()
    });
    body["text"]["format"]["schema"].clone()
}

#[test]
fn transform_json_schema_disallow_additional_properties() {
    let schema = sent(json!({
        "type": "object",
        "properties": {
            "foo": {"type": "string"},
            "bar": {"properties": {"x": false}},
            "baz": true,
            "counts": {"type": "object", "additionalProperties": {"type": "integer"}},
            "list": {"type": "array", "items": {"type": ["object", "null"]}},
            "one": {"anyOf": [{"type": "object"}, {"type": "null"}]},
            "named": {"$ref": "#/$defs/named"},
        },
        "$defs": {"named": {"type": "object", "properties": {}}},
    }));
    assert_eq!(schema["additionalProperties"], false);
    let fields = &schema["properties"];
    assert_eq!(fields["foo"], json!({"type": "string"}));
    assert_eq!(fields["bar"]["additionalProperties"], false);
    assert_eq!(fields["bar"]["properties"]["x"], false);
    assert_eq!(fields["baz"], true);
    // The value of the caller stays.
    let counts = &fields["counts"]["additionalProperties"];
    assert_eq!(*counts, json!({"type": "integer"}));
    assert_eq!(fields["list"]["items"]["additionalProperties"], false);
    assert_eq!(fields["one"]["anyOf"][0]["additionalProperties"], false);
    assert_eq!(fields["named"], json!({"$ref": "#/$defs/named"}));
    assert_eq!(schema["$defs"]["named"]["additionalProperties"], false);
}

#[test]
fn transform_json_schema_require_all_properties() {
    let schema = sent(json!({
        "properties": {
            "foo": {"type": "string"},
            "bar": {"properties": {"x": false}},
            "baz": true,
        },
        "required": ["foo"],
    }));
    let mut names = schema["required"].as_array().unwrap().clone();
    names.sort_by_key(ToString::to_string);
    assert_eq!(names, ["bar", "baz", "foo"]);
    assert_eq!(schema["properties"]["bar"]["required"], json!(["x"]));
}
