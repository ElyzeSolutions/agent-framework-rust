//! `ChatResponseFormatTests.cs`

use agent_framework_core::{ChatOptions, JsonSchemaFormat, ResponseFormat};
use serde_json::json;

use crate::requests::body_of;

/// Only a strict format needs the form of the service. Every other schema is the matter of the caller.
#[test]
fn serialization_for_json_schema_roundtrips() {
    let schema = json!({"type": "object", "properties": {"a": {"default": null}}, "x-own": [1, 2]});
    let sent = body_of(ChatOptions {
        response_format: Some(ResponseFormat::JsonSchema(JsonSchemaFormat {
            name: "name".into(),
            schema: schema.clone().into(),
            strict: false,
            description: Some("description".into()),
        })),
        ..ChatOptions::default()
    });
    assert_eq!(
        sent["text"]["format"],
        json!({
            "type": "json_schema",
            "name": "name",
            "description": "description",
            "schema": schema,
            "strict": false,
        })
    );
}
