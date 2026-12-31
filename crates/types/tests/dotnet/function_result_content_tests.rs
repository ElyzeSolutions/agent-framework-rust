//! `Contents/FunctionResultContentTests.cs`

use agent_framework_types::Content;
use serde_json::{from_value, json};

#[test]
fn json_deserialization_known_payload() {
    let saved = json!({
        "type": "function_result",
        "call_id": "call123",
        "result": "the result",
        "additional_properties": {"key": "val"},
    });
    let read: Content = from_value(saved).unwrap();
    let result = read.as_function_result().unwrap();
    assert_eq!(result.call_id, "call123");
    assert_eq!(result.result, Some(json!("the result")));
    assert_eq!(read.additional_properties["key"], "val");
}
