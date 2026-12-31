//! Questions and answers as contents of the agent.

use std::collections::BTreeMap;

use agent_framework_core::Session;
use agent_framework_core::types::{Content, JsonMap, Result};
use agent_framework_foundry_hosting_responses::testkit::messages_with_questions;
use serde_json::{Value, json};

use crate::support::approvals::{decide, pending, question};
use crate::support::{ask_in, content, map};

/// Reads an item in a session with these questions.
fn read(item: Value, questions: &[Content]) -> (Session, Result<Value>) {
    let session = Session::new();
    ask_in(&session, questions);
    let id = |it: &Content| it.as_approval_request().unwrap().id.clone();
    let ids: BTreeMap<String, String> = questions.iter().map(|it| (id(it), id(it))).collect();
    let items: [JsonMap; 1] = [map(item)];
    let message = messages_with_questions(&items, &session, &ids);
    let message = message.map(|messages| json!(messages.last().unwrap()));
    (session, message)
}

fn asked() -> Value {
    json!({
        "type": "mcp_approval_request", "id": "apr-1", "server_label": "srv", "name": "dangerous_tool", "arguments": "{}",
    })
}

/// The caller sees a question again. The call comes from the session.
fn assert_asked() {
    let (_, message) = read(asked(), &[question("apr-1")]);
    let message = message.unwrap();
    assert_eq!(message["role"], "assistant");
    let content = &message["contents"][0];
    assert_eq!(content["type"], "function_approval_request");
    assert_eq!(content["id"], "apr-1");
    assert_eq!(content["function_call"]["name"], "delete_file");
}

fn assert_decided(approve: bool) {
    let (_, message) = read(decide("apr-1", approve), &[question("apr-1")]);
    let message = message.unwrap();
    assert_eq!(message["role"], "user");
    let content = &message["contents"][0];
    assert_eq!(content["type"], "function_approval_response");
    assert_eq!(content["approved"], approve);
    assert_eq!(content["id"], "apr-1");
    assert_eq!(content["function_call"]["name"], "delete_file");
}

#[test]
fn test_output_item_mcp_approval_request_uses_native_session() {
    assert_asked();
}

#[test]
fn test_input_item_mcp_approval_request_uses_native_session() {
    assert_asked();
}

#[test]
fn test_output_item_mcp_approval_request_without_session_raises() {
    let (_, message) = read(asked(), &[]);
    let error = message.unwrap_err();
    assert!(
        error.message().contains("No native pending approval"),
        "{error}"
    );
}

#[test]
fn test_output_item_mcp_approval_response_without_session_raises() {
    let (_, message) = read(decide("apr-1", false), &[]);
    let error = message.unwrap_err();
    assert!(
        error.message().contains("No native pending approval"),
        "{error}"
    );
}

#[test]
fn test_output_item_mcp_approval_response_resolves_to_approval_response() {
    assert_decided(true);
}

#[test]
fn test_input_item_mcp_approval_response_resolves_to_approval_response() {
    assert_decided(false);
}

#[test]
fn test_approval_translation_preserves_native_request_identity() {
    for (id, hosted) in [
        ("replacement-generation", false),
        ("provider-approval-id", true),
    ] {
        let request = content(json!({
            "type": "function_approval_request", "id": id,
            "function_call": {
                "type": "function_call", "call_id": "provider-call", "name": "delete_file", "id": "native-call",
                "arguments": {"path": "/safe"}, "hosted": hosted,
            },
        }));
        let (session, message) = read(decide(id, true), std::slice::from_ref(&request));
        let answer = &message.unwrap()["contents"][0];
        assert_eq!(answer["id"], id);
        assert_eq!(answer["function_call"], json!(request)["function_call"]);
        assert_eq!(pending(&session).len(), 1);
    }
}
