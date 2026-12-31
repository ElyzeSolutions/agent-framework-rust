//! The parameters of a tool in a prompt.

use agent_framework_core::types::ErrorKind;
use agent_framework_core::{DescriptionFormat, ParameterFormat, describe_parameters};
use serde_json::{Value, json};

use ParameterFormat::{Compact, Json};

#[test]
fn test_normalize_tool_description_format_returns_detached_mapping() {
    let mut formats = json!({"lookup": "json"});
    let normalized = DescriptionFormat::try_from(&formats).unwrap();
    formats.as_object_mut().unwrap().clear();
    assert_eq!(
        normalized,
        DescriptionFormat::ByTool([("lookup".to_owned(), Json)].into())
    );
}

#[test]
fn test_normalize_tool_description_format_rejects_invalid_values() {
    // JSON has no number as a key, so Python's `{1: "json"}` cannot arrive here.
    for (value, kind) in [
        (json!("yaml"), ErrorKind::InvalidValue),
        (Value::Null, ErrorKind::InvalidType),
        (json!({"lookup": 1}), ErrorKind::InvalidType),
        (json!({"lookup": "yaml"}), ErrorKind::InvalidValue),
    ] {
        let error = DescriptionFormat::try_from(&value).unwrap_err();
        assert_eq!(error.kind(), kind, "{value}");
        assert!(error.message().contains("tool_description_format"));
    }
}

#[test]
fn test_format_tool_parameters_compact_preserves_scalar_metadata() {
    let schema = json!({
        "type": "object",
        "title": "InventoryInput",
        "properties": {
            "partNumber": {"type": "string", "description": "Part identifier", "title": "Part Number"},
            "units": {"type": "integer", "default": 1},
            "currency": {"type": "string", "enum": ["EUR", "USD"], "default": "EUR"},
            "price": {"type": "number"},
            "available": {"type": "boolean", "default": false},
            "empty": {"type": "null", "default": null},
        },
        "required": ["partNumber", "empty"],
    });
    let original = schema.clone();

    let (format, mut parameters) = describe_parameters(&schema, Compact);

    assert_eq!(format, Compact);
    assert_eq!(
        parameters,
        json!({
            "partNumber": {"type": "string", "required": true, "description": "Part identifier"},
            "units": {"type": "integer", "required": false, "default": 1},
            "currency": {"type": "string", "required": false, "enum": ["EUR", "USD"], "default": "EUR"},
            "price": {"type": "number", "required": false},
            "available": {"type": "boolean", "required": false, "default": false},
            "empty": {"type": "null", "required": true, "default": null},
        })
    );
    let currencies = parameters["currency"]["enum"].as_array_mut().unwrap();
    currencies.push(json!("GBP"));
    assert_eq!(schema, original);
}

#[test]
fn test_format_tool_parameters_does_not_infer_requiredness_from_defaults() {
    for required in [json!([]), json!(["value"])] {
        let schema = json!({
            "type": "object",
            "properties": {"value": {"type": "string", "default": "default"}},
            "required": required,
        });
        let (format, parameters) = describe_parameters(&schema, Compact);
        assert_eq!(format, Compact);
        assert_eq!(
            parameters["value"]["required"],
            json!(required != json!([]))
        );
        assert_eq!(parameters["value"]["default"], "default");
    }
}

#[test]
fn test_format_tool_parameters_empty_object() {
    for schema in [
        json!({"type": "object", "properties": {}}),
        json!({"type": "object", "properties": {}, "required": [], "title": "EmptyInput"}),
    ] {
        assert_eq!(describe_parameters(&schema, Compact), (Compact, json!({})));
    }
}

#[test]
fn test_format_tool_parameters_compact_falls_back_for_rich_properties() {
    for property in [
        json!({"type": "object", "properties": {"nested": {"type": "string"}}, "required": ["nested"]}),
        json!({"type": "array", "items": {"type": "integer"}}),
        json!({"$ref": "#/$defs/Address"}),
        json!({"anyOf": [{"type": "string"}, {"type": "null"}]}),
        json!({"type": ["string", "null"]}),
        json!({"type": "string", "minLength": 1}),
        json!({"type": "number", "minimum": 0}),
        json!({"type": "integer", "exclusiveMaximum": 10}),
        json!({"type": "string", "pattern": "^[A-Z]+$"}),
        json!({"type": "string", "format": "date-time"}),
        json!({"type": "string", "const": "fixed"}),
        json!({"type": "string", "x-custom-keyword": {"constraint": "custom"}}),
        json!({"type": "string", "allOf": [{"maxLength": 10}]}),
        json!({"description": "An unconstrained parameter"}),
        json!(true),
        json!(false),
    ] {
        let schema =
            json!({"type": "object", "properties": {"value": property}, "required": ["value"]});
        assert_eq!(describe_parameters(&schema, Compact), (Json, schema));
    }
}

#[test]
fn test_format_tool_parameters_compact_falls_back_for_root_constraints() {
    // JSON has no number as a key, so Python's `{"properties": {1: ...}}` cannot arrive here.
    for extra in [
        json!({"additionalProperties": false}),
        json!({"additionalProperties": {"type": "string"}}),
        json!({"$defs": {"Address": {"type": "string"}}}),
        json!({"oneOf": [{"required": ["value"]}, {"required": ["other"]}]}),
        json!({"dependentRequired": {"value": ["other"]}}),
        json!({"patternProperties": {"^x-": {"type": "integer"}}}),
        json!({"minProperties": 1}),
        json!({"x-custom-keyword": "preserve"}),
        json!({"required": ["unlisted"]}),
        json!({"required": "value"}),
        json!({"required": [1]}),
        json!({"properties": []}),
        json!({"properties": {"value": {"type": "string", "required": true}}}),
        json!({"type": "array"}),
    ] {
        let mut schema = json!({"type": "object", "properties": {"value": {"type": "string"}}});
        let fields = schema.as_object_mut().unwrap();
        fields.extend(extra.as_object().unwrap().clone());
        assert_eq!(describe_parameters(&schema, Compact), (Json, schema));
    }
}

#[test]
fn test_format_tool_parameters_full_schema_result_is_detached() {
    for format in [Compact, Json] {
        let schema = json!({
            "type": "object",
            "properties": {"value": {"$ref": "#/$defs/Value"}},
            "$defs": {"Value": {"type": "string", "enum": ["one", "two"]}},
            "required": ["value"],
            "additionalProperties": false,
        });
        let original = schema.clone();
        let (effective, mut parameters) = describe_parameters(&schema, format);
        assert_eq!((effective, &parameters), (Json, &original));
        let values = parameters["$defs"]["Value"]["enum"].as_array_mut().unwrap();
        values.push(json!("three"));
        assert_eq!(schema, original);
    }
}

#[test]
fn test_format_tool_parameters_json_preserves_simple_schema() {
    let schema =
        json!({"type": "object", "properties": {"value": {"type": "string", "title": "Value"}}});
    assert_eq!(describe_parameters(&schema, Json), (Json, schema));
}

#[test]
fn test_format_tool_parameters_does_not_treat_unconstrained_schema_as_empty() {
    for schema in [
        json!({}),
        json!({"properties": {"value": {"type": "string"}}}),
    ] {
        assert_eq!(describe_parameters(&schema, Compact), (Json, schema));
    }
}

#[test]
fn test_format_tool_parameters_rejects_unknown_format() {
    for name in ["other", ""] {
        let error = name.parse::<ParameterFormat>().unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(error.message().contains("parameter_format"));
    }
    for format in [Compact, Json] {
        assert_eq!(format.as_str().parse::<ParameterFormat>().unwrap(), format);
    }
}
