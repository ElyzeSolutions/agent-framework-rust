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

/// Types of a syntax tree contain each other in many places. Each of them must not be written out inside of each other one.
#[test]
fn types_that_contain_each_other_stay_small() {
    const TYPES: usize = 9;
    let field = |to: usize| {
        let place = format!("#/$defs/T{to}");
        (
            format!("f{to}"),
            json!({"$ref": place, "description": format!("Field {to}.")}),
        )
    };
    let node = || json!({"type": "object", "properties": (0..TYPES).map(field).collect::<Value>()});
    let schema = sent(ResponseFormat::schema(
        "tree",
        json!({
            "type": "object",
            "properties": {"root": {"$ref": "#/$defs/T0", "description": "The root."}},
            "$defs": (0..TYPES).map(|number| (format!("T{number}"), node())).collect::<Value>(),
        }),
    ));
    let root = &schema["properties"]["root"];
    assert_eq!(root["description"], "The root.");
    assert_eq!(root["properties"]["f1"], json!({"$ref": "#/$defs/T1"}));
    assert_eq!(
        schema["$defs"]["T0"]["properties"]["f1"]["description"],
        "Field 1."
    );
    assert!(schema.to_string().len() < 100_000);
}

/// Nothing refers to the definition, and it contains the whole schema.
#[test]
fn a_definition_can_contain_the_whole_schema() {
    let all = json!({"$ref": "#", "description": "All."});
    let schema = sent(ResponseFormat::schema(
        "tree",
        json!({
            "type": "object",
            "properties": {},
            "$defs": {"unused": {"type": "object", "properties": {"all": all}}},
        }),
    ));
    let field = &schema["$defs"]["unused"]["properties"]["all"];
    assert_eq!(field["description"], "All.");
    assert_eq!(
        field["$defs"]["unused"]["properties"]["all"],
        json!({"$ref": "#"})
    );
}

/// Different fields can have the same type, and each keeps its own description.
#[test]
fn fields_inside_of_a_written_out_type_keep_their_descriptions() {
    let field = |place: &str, text: &str| json!({"$ref": place, "description": text});
    let schema = sent(ResponseFormat::schema(
        "order",
        json!({
            "type": "object",
            "properties": {"main": field("#/$defs/part", "The main part.")},
            "$defs": {
                "part": {"type": "object", "properties": {
                    "from": field("#/$defs/day", "The first day."),
                    "to": field("#/$defs/day", "The last day."),
                }},
                "day": {"type": "string"},
            },
        }),
    ));
    let main = &schema["properties"]["main"]["properties"];
    assert_eq!(
        main["from"],
        json!({"type": "string", "description": "The first day."})
    );
    assert_eq!(
        main["to"],
        json!({"type": "string", "description": "The last day."})
    );
}

#[test]
#[ignore = "finding 13"]
fn review_strict_schema_closes_nested_object() {
    let schema = sent(ResponseFormat::schema(
        "Output",
        json!({
            "type":"object", "properties":{"detail":{
                "type":"object", "additionalProperties":true, "properties":{"name":{"type":"string"}}
            }}
        }),
    ));
    assert_eq!(
        schema["properties"]["detail"]["additionalProperties"],
        false
    );
}

#[test]
#[ignore = "finding 11"]
fn review_conversation_and_previous_response_are_exclusive() {
    let mut options = crate::requests::open(json!({"previous_response_id":"resp_old"}));
    options.conversation_id = Some("conv_new".into());
    let request = crate::requests::hello(options);
    if let Ok(prepared) = crate::requests::client().prepare(&request) {
        let body = prepared.to_json().unwrap();
        assert!(body.get("conversation").is_none() || body.get("previous_response_id").is_none());
    }
}
