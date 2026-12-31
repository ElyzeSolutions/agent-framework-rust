//! `Contents/CodeInterpreterToolCallContentTests.cs`

use agent_framework_types::{Content, ContentKind};
use serde_json::{Value, from_value, json};

use crate::support::is_content;

fn saved() -> Value {
    json!({
        "type": "code_interpreter_tool_call",
        "call_id": "ci-call1",
        "inputs": [
            {"type": "text", "text": "print('hello')", "additional_properties": {}},
            {"type": "hosted_file", "file_id": "file1", "additional_properties": {}},
        ],
    })
}

#[test]
fn serialization_roundtrips() {
    let inputs = vec![
        Content::text("print('hello')"),
        Content::hosted_file("file1"),
    ];
    is_content(Content::code_interpreter_call("ci-call1", inputs), saved());
}

#[test]
fn json_deserialization_known_payload() {
    let read: Content = from_value(saved()).unwrap();
    let ContentKind::CodeInterpreterCall(call) = &read.kind else {
        panic!("another kind: {read:?}");
    };
    assert_eq!(call.call_id.as_deref(), Some("ci-call1"));
    let [code, file] = call.inputs.as_deref().unwrap() else {
        panic!("two inputs in {call:?}");
    };
    assert_eq!(code.as_text(), Some("print('hello')"));
    assert_eq!(file, &Content::hosted_file("file1"));
}
