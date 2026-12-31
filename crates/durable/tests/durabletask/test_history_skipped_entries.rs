//! Summaries beside entries that the model does not get.

use agent_framework_durable::SessionState;
use serde_json::{Value, json};

use crate::history::{loaded, loaded_texts, names, rows, summary, work};
use crate::retention::{old, push, text};

fn row_texts(state: &SessionState) -> Vec<Value> {
    rows(state)
        .iter()
        .map(|row| row["contents"][0]["text"].clone())
        .collect()
}

#[test]
fn test_distinct_duplicate_public_ids_still_allow_identity_repair_and_idempotent_flush() {
    let mut state = SessionState::new();
    let messages = [
        text("duplicate", "user", "first"),
        text("duplicate", "user", "second"),
    ];
    push(&mut state, "request", Some("seed"), old(), &messages);
    work(&mut state, |messages| {
        assert_ne!(messages[0].message_id, messages[1].message_id);
    });
    assert_eq!(loaded_texts(&state), ["first", "second"]);
    assert_eq!(names(&state), ["duplicate", "durable_request_seed_1"]);
    assert!(
        rows(&state)
            .iter()
            .all(|row| row["messageId"] == "duplicate")
    );
}

#[test]
fn test_new_summary_prepended_in_buffer_stays_after_skipped_prefix_before_loaded_request() {
    for kind in ["error", "reasoning"] {
        let mut state = SessionState::new();
        let mut hidden = text(kind, "assistant", kind);
        if kind == "reasoning" {
            hidden["contents"] = json!([{"$type": "reasoning", "text": kind}]);
        }
        let entry = if kind == "error" {
            "errorResponse"
        } else {
            "response"
        };
        push(&mut state, entry, Some("hidden"), old(), &[hidden]);
        push(
            &mut state,
            "request",
            Some("seed"),
            old(),
            &[text("request", "user", "request")],
        );
        work(&mut state, |messages| {
            assert_eq!(messages.len(), 1);
            messages.insert(0, summary("summary", "summary", &["request"], false));
        });
        assert_eq!(row_texts(&state), [kind, "summary", "request"]);
    }
}

#[test]
fn test_new_summary_without_loaded_anchor_appends_after_existing_skipped_history() {
    let mut state = SessionState::new();
    push(
        &mut state,
        "errorResponse",
        Some("hidden"),
        old(),
        &[text("old", "assistant", "old")],
    );
    work(&mut state, |messages| {
        assert_eq!(messages.len(), 0);
        messages.push(summary("summary", "summary", &["old"], false));
    });
    assert_eq!(row_texts(&state), ["old", "summary"]);
}

#[test]
fn test_new_summary_in_empty_history_inserts_at_index_zero() {
    let mut state = SessionState::new();
    work(&mut state, |messages| {
        messages.push(summary("summary", "summary", &[], false));
    });
    assert_eq!(row_texts(&state), ["summary"]);
}

#[test]
fn test_new_summary_inserted_between_loaded_messages_keeps_loaded_predecessor_anchor() {
    let mut state = SessionState::new();
    let messages = [
        text("first", "user", "first"),
        text("second", "user", "second"),
    ];
    push(&mut state, "request", Some("seed"), old(), &messages);
    work(&mut state, |messages| {
        messages.insert(1, summary("summary", "summary", &["second"], false));
    });
    assert_eq!(row_texts(&state), ["first", "summary", "second"]);
    assert_eq!(state.message_count(), 3);
    assert_eq!(loaded(&state).len(), 3);
}
