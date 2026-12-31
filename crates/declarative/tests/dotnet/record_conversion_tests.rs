use agent_framework_core::ResponseFormat;
use agent_framework_declarative::{PropertySchema, Value};
use serde_json::{Value as Json, json};

use crate::kit::make;
use crate::support::read;

#[test]
fn to_object_preserves_nested_values_and_table_order_through_json() {
    let json = json!({
        "name": "report",
        "rows": [{"score": 2.5, "active": false}, {"score": 1, "active": true}],
    });
    assert_eq!(Value::from(json.clone()).to_json(), json);
}

#[test]
fn get_schema_produces_closed_nested_objects_and_typed_table_items() {
    let schema: PropertySchema = read!(PropertySchema, {
        "schemaName": "report",
        "schemaDescription": "Generated report",
        "properties": {
            "label": {"type": "string", "description": "Report label"},
            "enabled": {"type": "boolean"},
            "id": {"type": "guid"},
            "created": {"type": "dateTime"},
            "metadata": {"type": "object", "properties": {"date": {"type": "date"}}},
            "entries": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {"start": {"type": "time"}, "score": {"type": "number"}},
                },
            },
        },
    });
    assert_eq!(schema.name.as_deref(), Some("report"));
    assert_eq!(schema.description.as_deref(), Some("Generated report"));
    let expected = json!({
        "type": "object",
        "properties": {
            "label": {"type": "string", "description": "Report label"},
            "enabled": {"type": "boolean"},
            "id": {"type": "string"},
            "created": {"type": "string", "format": "date-time"},
            "metadata": {
                "type": "object",
                "properties": {"date": {"type": "string", "format": "date"}},
                "additionalProperties": false,
            },
            "entries": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "start": {"type": "string", "format": "time"},
                        "score": {"type": "number"},
                    },
                    "additionalProperties": false,
                },
            },
        },
    });
    assert_eq!(Json::Object(schema.to_json_schema()), expected);
}

#[test]
fn as_chat_response_format_empty_schema_does_not_force_json_output() {
    for (schema, has_format) in [
        ("{properties: {}}", false),
        ("{properties: {a: string}}", true),
    ] {
        let agent = make(&format!("kind: Prompt\noutputSchema: {schema}\n"));
        let format = agent.options().response_format.clone();
        assert_eq!(
            matches!(format, Some(ResponseFormat::JsonSchema(_))),
            has_format
        );
        assert_eq!(format.is_some(), has_format);
    }
}
