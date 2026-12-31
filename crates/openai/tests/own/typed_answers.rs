//! The schema of a Rust type, in the form that the service accepts.

use agent_framework_core::{ChatOptions, ResponseFormat};
use serde_json::{Value, json};

use crate::requests::body_of;

fn sent(format: ResponseFormat) -> Value {
    let body = body_of(ChatOptions {
        response_format: Some(format),
        ..ChatOptions::default()
    });
    body["text"]["format"]["schema"].clone()
}

#[derive(schemars::JsonSchema)]
#[expect(dead_code, reason = "only its schema is of interest")]
struct Order {
    /// The main part.
    main: Part,
    others: Vec<Part>,
    note: Option<String>,
    kind: Kind,
}

#[derive(schemars::JsonSchema)]
#[expect(dead_code, reason = "only its schema is of interest")]
struct Part {
    count: u32,
    day: Option<String>,
}

#[derive(schemars::JsonSchema)]
#[expect(dead_code, reason = "only its schema is of interest")]
enum Kind {
    /// It has parts.
    Large { parts: u32 },
    /// It has none.
    Small { reason: String },
}

/// Walks through all schemas of a schema.
fn each(schema: &Value, check: &mut impl FnMut(&Value)) {
    check(schema);
    for key in ["properties", "$defs"] {
        for (_, inner) in schema[key].as_object().into_iter().flatten() {
            each(inner, check);
        }
    }
    for inner in schema["anyOf"].as_array().into_iter().flatten() {
        each(inner, check);
    }
    if schema["items"].is_object() {
        each(&schema["items"], check);
    }
}

#[test]
fn a_rust_type_follows_the_rules_of_the_service() {
    let schema = sent(ResponseFormat::of::<Order>());
    let mut objects = 0;
    each(&schema, &mut |schema| {
        for key in ["oneOf", "format"] {
            assert!(schema.get(key).is_none(), "{key} in {schema}");
        }
        if schema.get("$ref").is_some() {
            assert_eq!(schema.as_object().unwrap().len(), 1, "{schema}");
        }
        if let Some(properties) = schema["properties"].as_object() {
            objects += 1;
            assert_eq!(schema["additionalProperties"], false);
            assert_eq!(
                schema["required"].as_array().unwrap().len(),
                properties.len()
            );
        }
    });
    assert!(objects > 4, "{schema}");
    // The description of the field stays, so the definition is written out beside it.
    let main = &schema["properties"]["main"];
    assert_eq!(main["description"], "The main part.");
    assert_eq!(main["properties"]["count"]["type"], "integer");
    assert_eq!(
        schema["properties"]["others"]["items"]["$ref"],
        "#/$defs/Part"
    );
}

#[test]
fn a_type_can_contain_itself() {
    let node = json!({
        "type": "object",
        "properties": {
            "left": {"$ref": "#/$defs/node", "description": "The left side."},
            "right": {"anyOf": [{"$ref": "#/$defs/node"}, {"type": "null"}], "default": null},
        },
    });
    let schema = sent(ResponseFormat::schema(
        "tree",
        json!({"$ref": "#/$defs/node", "$defs": {"node": node}}),
    ));
    assert!(schema.get("$ref").is_none());
    let only = json!({"$ref": "#/$defs/node"});
    assert_eq!(schema["properties"]["left"], only);
    assert_eq!(
        schema["properties"]["right"],
        json!({"anyOf": [only, {"type": "null"}]})
    );
    assert_eq!(schema["$defs"]["node"]["additionalProperties"], false);
}

#[test]
fn a_list_of_one_schema_is_that_schema() {
    let schema = sent(ResponseFormat::schema(
        "one",
        json!({
            "type": "object",
            "properties": {
                "format": {"allOf": [{"$ref": "#/$defs/text"}], "description": "A field with this name."},
                "day": {"type": "string", "format": "date"},
            },
            "$defs": {"text": {"type": "string", "format": "uri"}},
        }),
    ));
    let expected = json!({"type": "string", "description": "A field with this name."});
    assert_eq!(schema["properties"]["format"], expected);
    assert_eq!(schema["properties"]["day"]["format"], "date");
}
