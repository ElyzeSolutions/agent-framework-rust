//! The state of a session, and its JSON form.

use agent_framework_core::types::{ErrorKind, JsonMap, Message};
use agent_framework_core::{RunLease, RunRequest, Session, keys};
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

/// A type can lose something when it reads a value: the last digits of a long number, or a field that it does not know.
#[test]
fn a_read_never_changes_the_value() {
    #[derive(Clone, Deserialize, Serialize)]
    struct OnlyName {
        name: String,
    }
    let session = Session::new();
    session.set("sequence", 9_007_199_254_740_993_u64);
    session.set("person", json!({"name": "Ada", "role": "admin"}));
    let restored = serde_json::to_value(&session).unwrap();
    let restored: Session = serde_json::from_value(restored).unwrap();
    for session in [session, restored] {
        let (before, revision) = (session.state().unwrap(), session.revision());
        session.get::<f64>("sequence").unwrap().unwrap();
        let person: OnlyName = session.get("person").unwrap().unwrap();
        assert_eq!(person.name, "Ada");
        session.read("person", |_: Option<&OnlyName>| ()).unwrap();
        assert_eq!(session.revision(), revision);
        assert_eq!(session.state().unwrap(), before);
        let sequence: Option<u64> = session.get("sequence").unwrap();
        assert_eq!(sequence, Some(9_007_199_254_740_993));
    }
}

#[test]
fn a_read_after_a_change_sees_the_change() {
    let session = Session::new();
    session.set("count", 1_u64);
    assert_eq!(session.get::<f64>("count").unwrap(), Some(1.0));
    session
        .update("count", |count: &mut u64| *count = 2)
        .unwrap();
    assert_eq!(session.get::<f64>("count").unwrap(), Some(2.0));
    session
        .update("count", |count: &mut f64| *count += 0.5)
        .unwrap();
    assert_eq!(session.get::<f64>("count").unwrap(), Some(2.5));
    session.set("count", 3_u64);
    assert_eq!(session.get::<f64>("count").unwrap(), Some(3.0));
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

/// An agent that wraps another one holds the session, and the inner one works under the same right.
#[test]
fn an_inner_run_shares_the_session_with_the_run_around_it() {
    let session = Session::new();
    let request = |lease: &RunLease, session: &Session| {
        let mut request = RunRequest::new("Hi");
        request.session = Some(session.clone());
        request.values.typed_mut().insert(lease.for_inner());
        request
    };
    let outer = session.begin_run().unwrap();
    let mut inner_request = request(&outer, &session);
    let inner = inner_request.take_session().unwrap();
    assert!(inner.is_some());
    // The right was for one run. A tool with the same values is another one.
    assert!(inner_request.take_session().is_err());
    let late = request(&outer, &session);
    drop(outer);
    assert!(session.begin_run().is_err(), "the inner run still works");
    drop(inner);
    // Nobody holds the session any more, so an old right gives a new one.
    let mut late = late;
    let new = late.take_session().unwrap().unwrap();
    assert!(session.begin_run().is_err());
    drop(new);

    // The right for one session is none for another one.
    let other = Session::new();
    let outer = session.begin_run().unwrap();
    let busy = other.begin_run().unwrap();
    assert!(request(&outer, &other).take_session().is_err());
    drop(busy);
    assert!(request(&outer, &other).take_session().unwrap().is_some());
    assert!(RunRequest::new("Hi").take_session().unwrap().is_none());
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

/// The Python version reads the same session, so the names of the values are a contract.
#[test]
fn waiting_messages_have_the_name_of_python() {
    assert_eq!(keys::LATE_MESSAGES, "message_injection.pending_messages");
}

/// Another agent gets only the values of the program, so each name in `keys.rs` must be known as one of the framework.
#[test]
fn no_value_of_the_framework_is_one_of_the_program() {
    let source = include_str!("../../src/session/keys.rs");
    let lines = source.lines().filter(|line| line.starts_with("pub const "));
    let names: Vec<&str> = lines.filter_map(|line| line.split('"').nth(1)).collect();
    assert!(names.contains(&keys::APPROVALS));
    let open = names.into_iter().filter(|name| keys::is_of_program(name));
    assert_eq!(open.collect::<Vec<_>>(), [""; 0]);
    assert!(keys::is_of_program("customer"));
    assert!(!keys::is_of_program("_of_a_later_version"));
}

#[test]
fn a_value_goes_away_only_when_it_is_the_wanted_one() {
    let session = Session::new();
    session.set("owner", "ben".to_owned());
    let is_anna = |owner: &String| owner == "anna";
    assert!(!session.remove_if("owner", is_anna).unwrap());
    assert!(!session.remove_if("nothing", is_anna).unwrap());
    // A value with another form stays.
    session.remove_if("owner", |_: &u64| true).unwrap_err();
    assert!(session.contains("owner"));
    let revision = session.revision();
    let is_ben = |owner: &String| owner == "ben";
    assert!(session.remove_if("owner", is_ben).unwrap());
    assert!(!session.contains("owner"));
    assert!(session.revision() > revision);
}

#[test]
fn a_note_of_a_store_stays_in_the_process_and_is_no_change() {
    let session = Session::new();
    let before = session.revision();
    session.set_store_note("blob/1", "v1".to_owned());
    // A copy is the same session.
    let copy = session.clone();
    assert_eq!(copy.store_note::<String>("blob/1").as_deref(), Some("v1"));
    assert_eq!(copy.store_note::<String>("blob/2"), None);
    assert_eq!(copy.store_note::<u8>("blob/1"), None);
    assert_eq!(session.revision(), before);
    let json = serde_json::to_value(&session).unwrap();
    assert_eq!(json["state"], json!({}));
    let loaded: Session = serde_json::from_value(json).unwrap();
    assert_eq!(loaded.store_note::<String>("blob/1"), None);
}
