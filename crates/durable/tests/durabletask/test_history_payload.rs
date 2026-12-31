//! Links of a summary whose messages are gone.

use agent_framework_durable::SessionState;
use serde_json::json;

use crate::history::{names, saved_marks, summary, work};
use crate::retention::{old, push, text};

#[test]
fn test_summary_revision_repairs_links_for_sources_removed_from_working_buffer() {
    let with = |id: &str, role: &str, marks: serde_json::Value| {
        let mut message = text(id, role, id);
        message["extensionData"] = marks;
        message
    };
    let first = json!({"_summary_of_message_ids": [], "_summarized_by_summary_id": "summary"});
    let mut state = SessionState::new();
    push(
        &mut state,
        "request",
        Some("seed"),
        old(),
        &[
            with("first", "user", first.clone()),
            with(
                "second",
                "user",
                json!({"_summarized_by_summary_id": "summary"}),
            ),
            with(
                "summary",
                "assistant",
                json!({"_summary_of_message_ids": ["first"]}),
            ),
        ],
    );
    work(&mut state, |messages| {
        messages.retain(|message| message.message_id.as_deref() != Some("second"));
        messages.push(summary("new summary", "summary", &["second"], false));
    });
    let new = names(&state)[3].clone();
    assert_ne!(new, "summary");
    let saved = saved_marks(&state);
    assert_eq!(saved["first"], first);
    assert_eq!(
        saved["second"],
        json!({"_summarized_by_summary_id": new, "_excluded": true})
    );
}
