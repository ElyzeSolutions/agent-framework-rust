//! A host can look at what waits. A look changes nothing.

use agent_framework_core::types::Content;
use agent_framework_core::{Session, keys};
use agent_framework_engine::{
    collected_approval_ids, pending_approval_ids, pending_approvals, queued_approval_ids,
    waiting_host_calls,
};
use agent_framework_testkit::{FakeClient, answer};
use serde_json::{Value, json};

use super::{hosted_call, local_call, yes};

fn request(id: &str) -> Content {
    Content::approval_request(id, hosted_call(id, "tool", json!({}), "server"))
}

/// An answer that the session holds for this request.
fn held_answer(id: &str) -> Value {
    json!({
        "type": "function_approval_response",
        "id": id,
        "approved": true,
        "additional_properties": {"_approval_request_id": id},
    })
}

#[test]
fn test_loading_pending_approval_requests_does_not_create_state() {
    let session = Session::new();
    assert_eq!(pending_approvals(&session).unwrap().len(), 0);
    assert!(!session.contains(keys::APPROVALS));
    assert_eq!(session.revision(), 0);
}

#[test]
fn test_loading_pending_approval_ids_excludes_staged_decisions() {
    let session = Session::new();
    let state = json!({
        "pending_approval_requests": [
            request("pending").to_json(),
            request("group-staged").to_json(),
        ],
        "already_approved_approval_request_groups": [{
            "approval_request_ids": ["group-staged"],
            "approval_responses": [held_answer("group-staged")],
        }],
        "pending_mixed_pause_batch": {"items": [
            {"kind": "approval", "request": request("mixed-pending").to_json()},
            {
                "kind": "approval",
                "request": request("mixed-staged").to_json(),
                "response": held_answer("mixed-staged"),
            },
            {"kind": "host", "request": Content::function_call("host-call", "tool", "{}").to_json()},
        ]},
    });
    session.set(keys::APPROVALS, state);
    let revision = session.revision();
    let ids: Vec<_> = pending_approval_ids(&session)
        .unwrap()
        .into_iter()
        .collect();
    assert_eq!(ids, ["mixed-pending", "pending"]);
    assert_eq!(session.revision(), revision);
}

#[test]
fn test_loading_mixed_pause_host_calls_reads_pending_and_answered_without_mutation() {
    let first = local_call("occurrence-a", "host-a", "tool", json!({})).to_json();
    let second = local_call("occurrence-b", "host-b", "tool", json!({})).to_json();
    let actions = vec![json!({"type": "screenshot"})];
    let computer = Content::computer_call("computer-item", "computer", actions).unwrap();
    let done = Content::function_result("host-b", "done").to_json();
    let session = Session::new();
    assert_eq!(waiting_host_calls(&session).unwrap().len(), 0);
    let state = json!({"pending_mixed_pause_batch": {"items": [
        {"kind": "host", "request": first},
        {"kind": "host", "request": second, "response": done},
        {"kind": "host", "request": computer.to_json()},
        {"kind": "approval", "request": Content::approval_request("occurrence-a", hosted_call("host-a", "tool", json!({}), "s")).to_json()},
    ]}});
    session.set(keys::APPROVALS, state);
    let revision = session.revision();
    let calls: Vec<_> = waiting_host_calls(&session).unwrap().into_iter().collect();
    let call = |kind: &str, call_id: &str| (kind.to_owned(), call_id.to_owned());
    let expected = [
        (call("computer_tool_call", "computer"), true),
        (call("function_call", "host-a"), true),
        (call("function_call", "host-b"), false),
    ];
    assert_eq!(calls, expected);
    assert_eq!(session.revision(), revision);
}

#[test]
fn test_loading_queued_approval_ids_reads_all_middleware_states_without_mutating() {
    let collected = {
        let mut answer = yes(&request("queued-default"));
        let mark = ("_approval_request_id".to_owned(), json!("queued-default"));
        answer.additional_properties.extend([mark]);
        answer.to_json()
    };
    let session = Session::new();
    let own = json!({
        "queued_approval_requests": [request("queued-default").to_json()],
        "collected_approval_responses": [collected],
    });
    session.set(keys::APPROVALS, own);
    let other = json!({
        "rules": [],
        "queued_approval_requests": [request("queued-custom").to_json()],
        "collected_approval_responses": [collected],
    });
    session.set("custom_approval", other);
    let before = (session.state().unwrap(), session.revision());
    let queued: Vec<_> = queued_approval_ids(&session).unwrap().into_iter().collect();
    assert_eq!(queued, ["queued-custom", "queued-default"]);
    let collected: Vec<_> = collected_approval_ids(&session)
        .unwrap()
        .into_iter()
        .collect();
    assert_eq!(collected, ["queued-default"]);
    assert_eq!((session.state().unwrap(), session.revision()), before);
}

/// A look keeps the typed value. In Rust the type is private, so the test compares the number of changes and the JSON form.
#[tokio::test]
async fn test_loading_pending_approval_ids_does_not_convert_typed_state() {
    let session = Session::new();
    let (tool, _) = super::guarded("tool");
    let call = local_call("occurrence", "call", "tool", json!({}));
    let client = FakeClient::new([answer(vec![call])]);
    super::turn(&client, &[tool], &session, Vec::new(), false).await;
    let before = (super::stored(&session), session.revision());
    let ids = pending_approval_ids(&session).unwrap();
    assert_eq!(ids.into_iter().collect::<Vec<_>>(), ["occurrence"]);
    assert_eq!((super::stored(&session), session.revision()), before);
}
