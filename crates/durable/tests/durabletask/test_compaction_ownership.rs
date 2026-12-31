//! The time of an answer in the conversation.

use agent_framework_core::types::{AgentResponse, Message};
use agent_framework_durable::SessionState;
use chrono::DateTime;

use crate::history::{message, names, rows, turn};

fn answered(at: Option<&str>, messages: Vec<Message>) -> SessionState {
    let answer = AgentResponse {
        created_at: at.map(str::to_owned),
        messages,
        ..AgentResponse::default()
    };
    let mut state = SessionState::new();
    turn(&mut state, vec![Message::user("input")], &answer);
    state
}

fn time(state: &SessionState) -> String {
    let entry = state.entries().nth(1).unwrap();
    entry.created_at().unwrap().to_owned()
}

#[test]
fn test_history_after_run_preserves_raw_response_timestamp_and_allocates_unique_internal_ids() {
    let times = [
        "2026-09-17T09:00:00.123456789+01:00",
        "2026-09-17T08:00:00Z",
        "2026-09-17T08:00:00.120000+00:00",
    ];
    for at in times {
        let messages = vec![
            message("assistant", "first", "duplicate"),
            Message::assistant("second"),
            message("assistant", "third", "duplicate"),
        ];
        let state = answered(Some(at), messages);
        assert_eq!(time(&state), at);
        let ids: Vec<_> = rows(&state)[1..]
            .iter()
            .map(|row| row["messageId"].as_str().map(str::to_owned))
            .collect();
        let public = Some("duplicate".to_owned());
        assert_eq!(ids, [public.clone(), None, public]);
        let mut names = names(&state);
        names.sort();
        names.dedup();
        assert_eq!(names.len(), 4);
    }
}

#[test]
fn test_history_after_run_uses_an_aware_timestamp_fallback_for_missing_or_invalid_response_timestamps()
 {
    for at in [None, Some(""), Some("not-a-time")] {
        let state = answered(at, vec![Message::assistant("done")]);
        DateTime::parse_from_rfc3339(&time(&state)).unwrap();
    }
}
