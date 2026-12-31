//! The definitions of tools in the properties of an answer.

use agent_framework_types::{
    AgentResponse, AgentResponseUpdate, JsonMap, TOOL_DEFINITIONS, merge_properties,
};
use serde_json::{Value, json};

fn map(value: &Value) -> JsonMap {
    value.as_object().unwrap().clone()
}

fn definitions(schema: &Value) -> JsonMap {
    let definition = json!({"description": "d", "input_schema": schema});
    map(&json!({ TOOL_DEFINITIONS: {"f": definition} }))
}

fn is_marked(properties: &JsonMap) -> bool {
    properties[TOOL_DEFINITIONS]["f"]["schema_changed"] == json!(true)
}

#[test]
fn a_changed_schema_is_marked_whichever_wins() {
    let old = json!({"properties": {"a": {}}});
    let new = json!({"properties": {"b": {}}});
    for (incoming_wins, winner) in [(true, &new), (false, &old)] {
        let mut existing = definitions(&old);
        merge_properties(&mut existing, definitions(&new), incoming_wins);
        assert!(is_marked(&existing));
        assert_eq!(&existing[TOOL_DEFINITIONS]["f"]["input_schema"], winner);
    }
}

#[test]
fn the_mark_stays_when_the_first_schema_comes_back() {
    let (one, other) = (json!({"minimum": 1}), json!({"minimum": 1.5}));
    let mut existing = definitions(&one);
    for schema in [&other, &one, &one] {
        merge_properties(&mut existing, definitions(schema), true);
        assert!(is_marked(&existing));
    }
}

#[test]
fn the_order_of_the_names_is_no_change() {
    let one = serde_json::from_str(r#"{"type": "object", "properties": {}}"#).unwrap();
    let other = serde_json::from_str(r#"{"properties": {}, "type": "object"}"#).unwrap();
    let mut existing = definitions(&one);
    merge_properties(&mut existing, definitions(&other), true);
    assert!(!is_marked(&existing));
}

#[test]
fn other_properties_get_no_mark() {
    let mut existing = map(&json!({"x": {"f": {"input_schema": 1}}}));
    let incoming = map(&json!({"x": {"f": {"input_schema": 2}}}));
    merge_properties(&mut existing, incoming, true);
    assert_eq!(
        Value::Object(existing),
        json!({"x": {"f": {"input_schema": 2}}})
    );
}

#[test]
fn the_updates_of_a_stream_keep_the_mark() {
    let update = |schema: Value| AgentResponseUpdate {
        additional_properties: Some(definitions(&schema)),
        ..AgentResponseUpdate::default()
    };
    let updates = [update(json!({"minimum": 1})), update(json!({"minimum": 2}))];
    let answer = AgentResponse::from_updates(updates).unwrap();
    assert!(is_marked(&answer.additional_properties));
}
