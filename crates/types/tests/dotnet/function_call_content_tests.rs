//! `Contents/FunctionCallContentTests.cs`

use agent_framework_types::{Arguments, Content, FunctionCall};
use serde_json::{from_value, json, to_value};

fn read(more: &str) -> Content {
    let saved = r#"{"type":"function_call","call_id":"callId1","name":"functionName""#;
    serde_json::from_str(&format!("{saved}{more}}}")).unwrap()
}

#[test]
fn informational_only_deserialization() {
    for is_done in [true, false] {
        let content = read(&format!(r#","informational_only":{is_done}"#));
        let call = content.as_function_call().unwrap();
        assert_eq!(call.call_id, "callId1");
        assert_eq!(call.name, "functionName");
        assert_eq!(call.informational_only, is_done);
        assert_eq!(content.is_informational(), is_done);
    }
}

#[test]
fn informational_only_deserialized_to_false_when_missing() {
    assert!(!read("").is_informational());
}

#[test]
fn informational_only_roundtrip() {
    for is_done in [true, false] {
        let call = Content::from(FunctionCall {
            informational_only: is_done,
            ..FunctionCall::new("callId1", "functionName", r#"{"key":"value"}"#)
        });
        let read: Content = from_value(to_value(&call).unwrap()).unwrap();
        assert_eq!(read, call);
        assert_eq!(read.is_informational(), is_done);
    }
}

#[test]
fn create_from_parsed_arguments_object_json_input_returns_element_argument_dictionary() {
    let text = r#"{"Key1":{},"Key2":null,"Key3":[],"Key4":42,"Key5":true}"#;
    let call = FunctionCall::new("callId", "functionName", text);
    let map = call.arguments_map();
    assert_eq!(map.len(), 5);
    assert_eq!(map["Key1"], json!({}));
    assert_eq!(map["Key2"], json!(null));
    assert_eq!(map["Key3"], json!([]));
    assert_eq!(map["Key4"], json!(42));
    assert_eq!(map["Key5"], json!(true));
}

#[test]
fn json_deserialization_known_payload() {
    let saved = json!({
        "type": "function_call",
        "call_id": "call123",
        "name": "myFunction",
        "arguments": {"arg1": "value1", "arg2": 42},
        "informational_only": true,
        "additional_properties": {"key": "val"},
    });
    let read: Content = from_value(saved).unwrap();
    let call = read.as_function_call().unwrap();
    assert_eq!(call.call_id, "call123");
    assert_eq!(call.name, "myFunction");
    let Some(Arguments::Map(arguments)) = &call.arguments else {
        panic!("a map in {call:?}");
    };
    assert_eq!(arguments["arg1"], "value1");
    assert_eq!(arguments["arg2"].as_i64(), Some(42));
    assert!(call.informational_only);
    assert_eq!(read.additional_properties["key"], "val");
}
