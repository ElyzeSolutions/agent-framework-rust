//! `Contents/ToolApprovalResponseContentTests.cs`

use agent_framework_types::Content;
use serde_json::{from_value, json, to_value};

/// Python has no text with the reason.
#[test]
fn serialization_roundtrips() {
    let call = Content::function_call("call123", "functionName", r#"{"arg1":123}"#);
    let response = Content::approval_response("request123", true, Some(call.clone()));
    let read: Content = from_value(to_value(&response).unwrap()).unwrap();
    assert_eq!(read, response);
    let response = read.as_approval_response().unwrap();
    assert_eq!(response.id, "request123");
    assert!(response.approved);
    assert_eq!(response.function_call.as_deref(), Some(&call));
}

#[test]
fn json_deserialization_known_payload() {
    let saved = json!({
        "type": "function_approval_response",
        "id": "req-abc123",
        "approved": true,
        "function_call": {"type": "function_call", "call_id": "call1", "name": "myFunc"},
        "additional_properties": {"key": "val"},
    });
    let read: Content = from_value(saved).unwrap();
    let response = read.as_approval_response().unwrap();
    assert_eq!(response.id, "req-abc123");
    assert!(response.approved);
    let call = response.function_call.as_ref().unwrap();
    assert_eq!(call.as_function_call().unwrap().name, "myFunc");
    assert_eq!(read.additional_properties["key"], "val");
}
