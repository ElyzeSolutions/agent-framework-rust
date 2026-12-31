//! `Contents/ToolApprovalRequestContentTests.cs`

use agent_framework_types::Content;
use serde_json::{from_value, json, to_value};

use crate::support::calls;

#[test]
fn create_response_returns_expected_response() {
    for approved in [true, false] {
        for call in calls() {
            let request = Content::approval_request("req-1", call.clone());
            let content = request.to_approval_response(approved).unwrap();
            let response = content.as_approval_response().unwrap();
            assert_eq!(response.id, "req-1");
            assert_eq!(response.approved, approved);
            assert_eq!(response.function_call.as_deref(), Some(&call));
        }
    }
}

#[test]
fn serialization_roundtrips() {
    let call = Content::function_call("call123", "functionName", r#"{"arg1":123}"#);
    let request = Content::approval_request("request123", call.clone());
    let saved = to_value(&request).unwrap();
    assert_eq!(saved["type"], "function_approval_request");
    assert_eq!(saved["id"], "request123");
    assert_eq!(saved["user_input_request"], json!(true));
    let read: Content = from_value(saved).unwrap();
    let request = read.as_approval_request().unwrap();
    assert_eq!(request.id, "request123");
    assert_eq!(*request.function_call, call);
}
