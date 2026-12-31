//! The state of a conversation.

use agent_framework_a2a::A2ASession;
use agent_framework_a2a::protocol::TaskState;
use agent_framework_core::Session;
use serde_json::{Value, json};

fn again(session: &Session) -> Session {
    serde_json::from_value(serde_json::to_value(session).unwrap()).unwrap()
}

#[test]
fn serialize_and_deserialize_session_async_preserves_pending_task_and_state_bag_async() {
    let state = A2ASession {
        context_id: Some("ctx-1".to_owned()),
        task_id: Some("task-1".to_owned()),
        task_state: Some(TaskState::InputRequired),
    };
    let session = state.to_session();
    session.set("destination", "Seattle".to_owned());
    let restored = again(&session);
    assert_eq!(A2ASession::of(&restored), state);
    let destination: Option<String> = restored.get("destination").unwrap();
    assert_eq!(destination.as_deref(), Some("Seattle"));
}

#[test]
fn serialize_and_deserialize_session_async_preserves_context_without_pending_task_async() {
    let session = Session::new();
    // Another program can write each field that is not there as null.
    let id = json!({"context_id": "ctx-1", "task_id": null, "task_state": null});
    session.set_service_id(Some(id));
    let restored = again(&session);
    assert_eq!(A2ASession::of(&restored), A2ASession::in_context("ctx-1"));
}

#[test]
fn deserialize_session_async_rejects_non_object_snapshot_async() {
    for snapshot in [Value::Null, json!([])] {
        let read = serde_json::from_value::<Session>(snapshot);
        read.unwrap_err();
    }
}
