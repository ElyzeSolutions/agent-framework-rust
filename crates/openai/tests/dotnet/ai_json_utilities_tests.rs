//! `AIJsonUtilitiesTests.cs`, for the schemas of typed answers.

use agent_framework_core::{ChatOptions, JsonSchemaFormat, ResponseFormat};
use serde_json::{Value, json};

use crate::requests::{body_of, client, hello};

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
    assert_eq!(fields["list"]["items"]["additionalProperties"], false);
    assert_eq!(fields["one"]["anyOf"][0]["additionalProperties"], false);
    assert_eq!(fields["named"], json!({"$ref": "#/$defs/named"}));
    assert_eq!(schema["$defs"]["named"]["additionalProperties"], false);
}

/// The other half of that test: the rule of the caller stays. The service refuses such an object in the strict mode, so there it is an
/// error before the request, and without that mode the schema goes out as it is.
#[test]
fn transform_json_schema_disallow_additional_properties_keeps_the_rule_of_the_caller() {
    let schema = json!({
        "type": "object",
        "properties": {
            "counts": {"type": "object", "additionalProperties": {"type": "integer"}},
        },
    });
    let options = |strict| ChatOptions {
        response_format: Some(ResponseFormat::JsonSchema(JsonSchemaFormat {
            name: "answer".to_owned(),
            schema: schema.clone().into(),
            strict,
            description: None,
        })),
        ..ChatOptions::default()
    };
    let error = client().prepare(&hello(options(true))).unwrap_err();
    assert!(error.message().contains("'properties.counts'"), "{error}");
    assert_eq!(body_of(options(false))["text"]["format"]["schema"], schema);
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
