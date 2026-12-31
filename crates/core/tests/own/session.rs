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

#[test]
fn a_number_that_json_cannot_hold_is_an_error_with_its_place() {
    #[derive(Default, Serialize, Deserialize)]
    struct Deep {
        by_name: std::collections::BTreeMap<String, Vec<Option<f32>>>,
    }
    let session = Session::new();
    let mut deep = Deep::default();
    deep.by_name
        .insert("a".to_owned(), vec![None, Some(1.5), Some(f32::NAN)]);
    session.set("fine", json!([1.5, null]));
    session.set("deep", deep);
    let error = session.state().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Storage);
    assert!(
        error
            .message()
            .contains("state.deep.by_name.a[2] must be a finite float."),
        "{error}"
    );
    assert!(serde_json::to_string(&session).is_err());
    session.set("deep", Some(f64::MAX));
    assert_eq!(session.state().unwrap()["deep"], json!(f64::MAX));
}

#[test]
#[ignore = "finding 1"]
fn review_numeric_read_preserves_stored_integer() {
    let session = Session::new();
    session.set("sequence", 9_007_199_254_740_993_u64);
    let before = session.state().unwrap();
    let revision = session.revision();
    let _approximation = session.get::<f64>("sequence").unwrap();
    assert_eq!(session.revision(), revision);
    assert_eq!(session.state().unwrap(), before);
}
