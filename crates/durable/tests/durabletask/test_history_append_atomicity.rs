//! New messages go into the state all together, or not at all.

use agent_framework_core::types::{AgentResponse, Message};
use agent_framework_core::{Session, keys};
use agent_framework_durable::SessionState;
use agent_framework_durable::history::take;
use serde_json::{Value, json};

use crate::history::{TURN, names, rows, turn};

#[test]
fn test_valid_batch_uses_one_ordinal_and_deterministic_internal_ids() {
    let run = || {
        let mut state = SessionState::new();
        let answer = AgentResponse::new(vec![Message::assistant("a"), Message::assistant("b")]);
        turn(&mut state, vec![Message::user("q")], &answer);
        assert!(rows(&state).iter().all(|row| row["messageId"].is_null()));
        names(&state)
    };
    let names = run();
    assert_eq!(names, run());
    let different: std::collections::BTreeSet<_> = names.iter().collect();
    assert_eq!(different.len(), 3);
    assert!(names.iter().all(|name| name.contains(TURN)), "{names:?}");
}

#[test]
fn test_malformed_mutable_non_list_buffer_is_rejected_without_partial_extension() {
    let session = Session::new();
    let bag = json!({"messages": {"0": null}, "caller": {"keep": true}});
    session.set(keys::HISTORY, bag.clone());
    let error = take(&session, keys::HISTORY).unwrap_err();
    assert!(error.message().contains("working buffer must be a list"));
    let kept: Option<Value> = session.get(keys::HISTORY).unwrap();
    assert_eq!(kept, Some(bag));
}
