//! The state of a session, and its JSON form.

use agent_framework_core::types::{ErrorKind, JsonMap, Message};
use agent_framework_core::{Session, keys};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
struct Counter {
    count: u32,
    #[serde(flatten)]
    unknown: JsonMap,
}

#[test]
fn a_session_of_the_python_version_keeps_what_rust_does_not_know() {
    let saved = json!({
        "type": "session",
        "session_id": "s1",
        "service_session_id": {"context": "c", "task": "t"},
        "state": {
            "in_memory": {"messages": [{"type": "message", "role": "user", "contents": [{"type": "text", "text": "Hi"}]}]},
            "counter": {"count": 3, "new_in_python": true},
            "other": {"type": "a_python_type", "deep": [1, {"x": null}]},
        },
    });
    let session: Session = serde_json::from_value(saved.clone()).unwrap();
    assert_eq!(session.id(), "s1");
    session.update(keys::HISTORY, |_: &mut Value| ()).unwrap();
    session
        .update("counter", |counter: &mut Counter| counter.count += 1)
        .unwrap();
    let mut expected = saved;
    expected["state"]["counter"]["count"] = json!(4);
    assert_eq!(serde_json::to_value(&session).unwrap(), expected);
}

#[test]
fn a_value_with_another_form_is_an_error_and_stays() {
    let session = Session::new();
    session.set("value", json!("text"));
    let error = session
        .update("value", |counter: &mut Counter| counter.count += 1)
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Storage);
    assert_eq!(session.get::<String>("value").unwrap().unwrap(), "text");
}

#[test]
fn a_long_history_is_read_one_time() {
    let session = Session::with_id("s");
    session.set("messages", vec![Message::user("one")]);
    let pointer = |messages: Option<&Vec<Message>>| messages.unwrap().as_ptr() as usize;
    let first = session.read("messages", pointer).unwrap();
    assert_eq!(session.read("messages", pointer).unwrap(), first);
}

#[test]
fn a_store_can_see_that_nothing_changed() {
    let session = Session::new();
    let start = session.revision();
    session.get::<Value>("missing").unwrap();
    assert!(!session.remove("missing"));
    session.set_service_id(None);
    assert_eq!(session.revision(), start);
    session.set("value", 1);
    assert!(session.revision() > start);
}

#[test]
fn two_runs_never_share_a_session_at_the_same_time() {
    let session = Session::new();
    let lease = session.begin_run().unwrap();
    assert_eq!(
        session.clone().begin_run().unwrap_err().kind(),
        ErrorKind::AgentInvalidRequest
    );
    drop(lease);
    assert!(session.begin_run().is_ok());
}

/// The Python version reads the same session, so the names of the values are a contract.
#[test]
fn waiting_messages_have_the_name_of_python() {
    assert_eq!(keys::LATE_MESSAGES, "message_injection.pending_messages");
}
