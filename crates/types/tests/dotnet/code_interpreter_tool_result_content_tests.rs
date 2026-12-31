//! `Contents/CodeInterpreterToolResultContentTests.cs`

use agent_framework_types::{Content, ContentKind};
use serde_json::{Value, from_value, json};

use crate::support::is_content;

fn saved() -> Value {
    json!({
        "type": "code_interpreter_tool_result",
        "call_id": "ci-call1",
        "outputs": [
            {"type": "text", "text": "hello", "additional_properties": {}},
            {"type": "hosted_file", "file_id": "result.png", "additional_properties": {}},
        ],
    })
}

#[test]
fn serialization_roundtrips() {
    let outputs = vec![Content::text("hello"), Content::hosted_file("result.png")];
    is_content(
        Content::code_interpreter_result("ci-call1", outputs),
        saved(),
    );
}

#[test]
fn json_deserialization_known_payload() {
    let read: Content = from_value(saved()).unwrap();
    let ContentKind::CodeInterpreterResult(result) = &read.kind else {
        panic!("another kind: {read:?}");
    };
    assert_eq!(result.call_id.as_deref(), Some("ci-call1"));
    let [text, file] = result.outputs.as_deref().unwrap() else {
        panic!("two outputs in {result:?}");
    };
    assert_eq!(text.as_text(), Some("hello"));
    assert_eq!(file, &Content::hosted_file("result.png"));
}
