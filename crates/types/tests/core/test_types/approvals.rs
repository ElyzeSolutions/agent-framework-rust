//! Requests to a person and the answers, and the ids of a call.

use agent_framework_types::{Arguments, Content, ErrorKind, FunctionCall};
use serde_json::{Value, json};

use super::{object, read, reread};
use crate::logs::logs_of;

fn requested(request: &Content) -> &Content {
    &request.as_approval_request().unwrap().function_call
}

fn call_with_id(id: &str) -> FunctionCall {
    FunctionCall {
        id: Some(id.into()),
        ..FunctionCall::new("provider-call", "f", "")
    }
}

#[test]
fn test_function_approval_request_and_response_creation() {
    let call = Content::function_call("call-1", "do_something", object(json!({"a": 1})));
    let request = Content::approval_request("req-1", call.clone());
    assert_eq!(request.type_name(), "function_approval_request");
    assert_eq!(requested(&request), &call);
    assert_eq!(request.as_approval_request().unwrap().id, "req-1");
    assert!(request.user_input_request);

    let content = request.to_approval_response(true).unwrap();
    assert_eq!(content.type_name(), "function_approval_response");
    assert!(!content.user_input_request);
    let response = content.as_approval_response().unwrap();
    assert!(response.approved);
    assert_eq!(response.function_call.as_deref(), Some(&call));
    assert_eq!(response.id, "req-1");

    let error = call.to_approval_response(true).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Content);
}

#[test]
fn test_function_approval_serialization_roundtrip() {
    let call = Content::function_call("c2", "f", r#"{"x":1}"#);
    let request = Content::approval_request("id-2", call).with_property("meta", 1);
    let loaded = reread(&request);
    assert_eq!(loaded.as_approval_request().unwrap().id, "id-2");
    assert_eq!(loaded.additional_properties, request.additional_properties);
    assert_eq!(requested(&loaded), requested(&request));
    assert!(loaded.user_input_request);
}

#[test]
fn test_function_call_occurrence_id_roundtrips_without_regeneration() {
    let restored = reread(&call_with_id("af-call-existing").into());
    let call = restored.as_function_call().unwrap();
    assert_eq!(call.id.as_deref(), Some("af-call-existing"));
    assert_eq!(call.call_id, "provider-call");
}

#[test]
fn test_local_function_approval_request_warns_for_legacy_occurrence_identity() {
    let call = call_with_id("af-call-occurrence");
    let (request, logs) = logs_of(|| Content::approval_request("provider-call", call.clone()));
    assert_eq!(logs.len(), 1, "{logs:?}");
    assert!(logs[0].starts_with("WARN"), "{logs:?}");
    assert!(logs[0].contains("differs from the id"), "{logs:?}");
    assert!(logs[0].contains("legacy"), "{logs:?}");
    assert_eq!(request.as_approval_request().unwrap().id, "provider-call");
    assert_eq!(requested(&request).as_function_call(), Some(&call));

    let (_, logs) = logs_of(|| Content::approval_request("af-call-occurrence", call));
    assert_eq!(logs, [""; 0]);
}

#[test]
fn test_hosted_function_approval_request_allows_provider_request_identity_without_warning() {
    let call = Content::from(FunctionCall {
        hosted: true,
        server_name: Some("provider".into()),
        ..call_with_id("af-call-occurrence")
    })
    .with_property("server_label", "provider");
    let (request, logs) = logs_of(|| Content::approval_request("provider-approval-request", call));
    let id = &request.as_approval_request().unwrap().id;
    assert_eq!(id, "provider-approval-request");
    assert_eq!(logs, [""; 0]);
}

#[test]
fn test_legacy_function_call_deserialization_does_not_generate_an_occurrence_id() {
    let saved =
        json!({"type": "function_call", "call_id": "legacy-call", "name": "f", "arguments": {}});
    let (restored, logs) = logs_of(|| read(saved));
    assert_eq!(restored.as_function_call().unwrap().id, None);
    assert_eq!(logs, [""; 0]);
}

/// Python has a request without a call. Here a request always has one, and saved data without it is a content that nobody can
/// approve.
#[test]
fn test_function_approval_request_function_call_none_guard() {
    let content = read(json!({"type": "function_approval_request", "id": "req-none"}));
    assert_eq!(content.type_name(), "function_approval_request");
    assert_eq!(content.as_approval_request(), None);
    assert!(content.to_approval_response(true).is_err());

    let arguments = object(json!({"a": 1}));
    let call = Content::function_call("call-1", "do_something", arguments.clone());
    let request = Content::approval_request("req-1", call);
    let call = requested(&request).as_function_call().unwrap();
    assert_eq!(call.name, "do_something");
    assert_eq!(call.arguments, Some(Arguments::Map(arguments)));
}

#[test]
fn test_function_approval_accepts_mcp_call() {
    let call = Content::mcp_call("c-mcp", "srv", "tool", object(json!({"x": 1})));
    let request = Content::approval_request("req-mcp", call.clone());
    assert_eq!(requested(&request), &call);
    assert_eq!(requested(&request).to_json()["call_id"], "c-mcp");
    assert!(requested(&request).is_informational());
    assert_eq!(reread(&request), request);
}

fn saved_response(approved: &Value) -> Value {
    json!({
        "type": "function_approval_response",
        "id": "response123",
        "approved": approved,
        "function_call": {"type": "function_call", "call_id": "call123", "name": "test_func",
            "arguments": {"param": "value"}},
    })
}

#[test]
fn test_function_approval_response_content_serialization() {
    let content = read(saved_response(&json!(true)));
    let response = content.as_approval_response().unwrap();
    assert!(response.approved);
    let call = response.function_call.as_deref().unwrap();
    assert_eq!(call.type_name(), "function_call");
    assert_eq!(call.as_function_call().unwrap().call_id, "call123");

    let data = serde_json::to_value(&content).unwrap();
    assert_eq!(data["function_call"]["call_id"], "call123");
}

#[test]
fn test_function_approval_response_deserialization_rejects_non_boolean_decisions() {
    for approved in [
        json!("false"),
        json!("no"),
        json!(1),
        json!("0"),
        json!(0),
        json!(null),
    ] {
        let response = read(saved_response(&approved));
        let response = response.as_approval_response().unwrap();
        assert!(!response.approved, "{approved}");
    }
}

#[test]
fn test_oauth_consent_request_creation() {
    let link = "https://login.microsoftonline.com/common/oauth2/authorize?client_id=abc";
    let content = Content::consent_request(link);
    assert_eq!(content.type_name(), "oauth_consent_request");
    assert_eq!(content.to_json()["consent_link"], link);
    assert!(content.user_input_request);
}

#[test]
fn test_oauth_consent_request_serialization_roundtrip() {
    let link = "https://login.microsoftonline.com/consent";
    let content = Content::consent_request(link);
    let data = content.to_json();
    assert_eq!(data["type"], "oauth_consent_request");
    assert_eq!(data["consent_link"], link);
    assert_eq!(data["user_input_request"], true);
    assert_eq!(reread(&content), content);
}
