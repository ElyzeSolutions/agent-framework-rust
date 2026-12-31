//! One wrong message changes nothing, and an unchanged conversation stays as it is.

use agent_framework_durable::SessionState;
use agent_framework_durable::history::{load, save};
use serde_json::json;

use crate::history::{check_quiet, end, loaded_texts, message, names, rows, summary, work};
use crate::retention::{old, push, text};

fn two(kind: &str) -> SessionState {
    let mut messages = [
        text("first", "user", "first"),
        text("second", "user", "second"),
    ];
    match kind {
        "anonymous" => {
            for message in &mut messages {
                message.as_object_mut().unwrap().remove("messageId");
            }
        }
        "duplicate" => messages[1]["messageId"] = "first".into(),
        _ => {}
    }
    let mut state = SessionState::new();
    push(&mut state, "request", Some("seed"), old(), &messages);
    state
}

const KINDS: [&str; 3] = ["unique", "anonymous", "duplicate"];

/// Python has a value that is no JSON here. In this version only a link can be wrong.
#[test]
fn test_flush_invalid_working_message_leaves_repairs_insertions_and_binding_unchanged() {
    for kind in KINDS {
        for has_prefix in [false, true] {
            let mut state = two(kind);
            let before = state.clone();
            let mut messages = Vec::new();
            if has_prefix {
                messages.push(summary("new summary", "summary", &[], false));
            }
            let mut wrong = message("assistant", "wrong", "wrong");
            let links = json!([1]);
            wrong
                .additional_properties
                .insert("_summary_of_message_ids".to_owned(), links);
            messages.push(wrong);
            for _ in 0..2 {
                save(&mut state, &messages, end(None)).unwrap_err();
                assert_eq!(state, before);
            }
        }
    }
}

#[test]
fn test_flush_json_valid_unhashable_summary_links_do_not_leave_an_inserted_revision() {
    let mut state = two("unique");
    let before = state.clone();
    let mut messages = load(&state).unwrap();
    let mut wrong = message("assistant", "reused summary ID", "first");
    let links = json!([["first"]]);
    wrong
        .additional_properties
        .insert("_summary_of_message_ids".to_owned(), links);
    messages.insert(1, wrong);
    let error = save(&mut state, &messages, end(None)).unwrap_err();
    let text = "Summary links must contain only string message IDs.";
    assert_eq!(error.message(), text);
    assert_eq!(state, before);
}

#[test]
fn test_valid_summary_stages_once_without_replacing_existing_messages() {
    for kind in KINDS {
        let mut state = two(kind);
        let public = |state: &SessionState| -> Vec<_> {
            let rows = rows(state);
            let old = rows.iter().filter(|row| row["role"] == "user");
            old.map(|row| row["messageId"].clone()).collect()
        };
        let ids = public(&state);
        work(&mut state, |messages| {
            messages.insert(1, summary("new summary", "summary", &[], false));
        });
        assert_eq!(loaded_texts(&state), ["first", "new summary", "second"]);
        assert_eq!(state.entries().count(), 3);
        assert_eq!(public(&state), ids);
        assert_eq!(names(&state)[1], "summary");
        check_quiet(&state);
    }
}

#[test]
fn test_loaded_non_summary_content_edits_are_not_persisted_or_newly_validated() {
    let mut state = two("unique");
    let before = rows(&state);
    let annotation = json!({"values": [null, false, 0, 0.0]});
    work(&mut state, |messages| {
        messages[1].contents = message("user", "working-only edit", "").contents;
        let properties = &mut messages[1].additional_properties;
        properties.insert("annotation".to_owned(), annotation.clone());
    });
    let after = rows(&state);
    assert_eq!(after[0], before[0]);
    assert_eq!(after[1]["contents"], before[1]["contents"]);
    assert_eq!(after[1]["messageId"], "second");
    assert_eq!(after[1]["extensionData"], json!({"annotation": annotation}));
}

#[test]
fn test_unique_ids_and_unchanged_buffer_are_a_noop_for_canonical_objects() {
    check_quiet(&two("unique"));
}
