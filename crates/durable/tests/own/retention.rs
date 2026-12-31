//! Limits of the size of a state, beyond the tests of Python.

use std::time::{Duration, Instant};

use agent_framework_durable::{
    Retention, RetentionMode, SessionState, StateBudget, StateCapacityError,
};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};

fn long(turns: usize) -> SessionState {
    let entry = |turn: usize, kind: &str, role: &str| {
        let content = json!({"$type": "text", "text": "some words"});
        let message = json!({
            "role": role, "messageId": format!("{role}-{turn}"), "contents": [content],
            "extensionData": {"_excluded": turn.is_multiple_of(2)},
        });
        let at = "2020-01-01T00:00:00Z";
        json!({"$type": kind, "correlationId": format!("turn-{turn}"), "createdAt": at, "messages": [message]})
    };
    let entries: Vec<_> = (0..turns)
        .flat_map(|turn| {
            [
                entry(turn, "request", "user"),
                entry(turn, "response", "assistant"),
            ]
        })
        .collect();
    let mut json = SessionState::new().into_json();
    if let Some(data) = json.get_mut("data").and_then(Value::as_object_mut) {
        data.insert("conversationHistory".to_owned(), entries.into());
    }
    SessionState::from_json(json).unwrap()
}

fn now() -> DateTime<Utc> {
    "2026-12-01T00:00:00Z".parse().unwrap()
}

#[test]
fn a_long_conversation_takes_a_short_time() {
    let mut state = long(20_000);
    let start = Instant::now();
    let rules = Retention::new()
        .with_mode(RetentionMode::FollowCompaction)
        .with_budget(StateBudget::Bytes(1_000_000));
    let removed = rules.enforce(&mut state, 0, None, now()).unwrap();
    assert_eq!(removed.hidden, 20_000);
    assert!(removed.oldest > 10_000);
    assert!(
        start.elapsed() < Duration::from_secs(20),
        "{:?}",
        start.elapsed()
    );
}

#[test]
fn an_error_of_the_framework_still_says_the_sizes() {
    let rules = Retention::new().with_budget(StateBudget::Bytes(100));
    let error = rules.enforce(&mut long(1), 0, None, now()).unwrap_err();
    let sizes = StateCapacityError::of(&error).unwrap();
    assert_eq!(sizes.budget, 100);
    assert!(sizes.floor > 100);
    assert!(!error.to_string().contains("some words"));
}
