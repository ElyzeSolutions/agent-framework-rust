//! `Contents/InputResponseContentTests.cs`

use agent_framework_types::Content;
use serde_json::{from_value, json};

use crate::support::{calls, come_back};

#[test]
fn serialization_derived_types_roundtrips() {
    let responses = calls().into_iter().map(|call| {
        let request = Content::approval_request("r", call);
        request.to_approval_response(true).unwrap()
    });
    come_back(&responses.collect::<Vec<_>>());
}

/// Python has no text with the reason.
#[test]
fn json_deserialization_known_payload() {
    let saved = json!({
        "type": "function_approval_response",
        "id": "req-abc123",
        "approved": false,
        "function_call": {"type": "function_call", "call_id": "call1", "name": "myFunc"},
        "additional_properties": {"key": "val"},
    });
    let read: Content = from_value(saved).unwrap();
    let response = read.as_approval_response().unwrap();
    assert_eq!(response.id, "req-abc123");
    assert!(!response.approved);
    let call = response.function_call.as_ref().unwrap();
    let call = call.as_function_call().unwrap();
    assert_eq!(
        (call.call_id.as_str(), call.name.as_str()),
        ("call1", "myFunc")
    );
    assert_eq!(read.additional_properties["key"], "val");
}
