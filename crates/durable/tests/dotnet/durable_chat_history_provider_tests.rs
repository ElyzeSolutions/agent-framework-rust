//! Which saved messages the model gets again.

use agent_framework_durable::{SessionState, history};
use serde_json::{Value, json};

fn message(role: &str, contents: &Value) -> Value {
    json!({"role": role, "contents": contents})
}

fn text(role: &str, text: &str) -> Value {
    message(role, &json!([{"$type": "text", "text": text}]))
}

fn entry(kind: &str, turn: &str, messages: &[Value]) -> Value {
    json!({
        "$type": kind,
        "correlationId": turn,
        "createdAt": "2026-07-27T12:34:55Z",
        "messages": messages,
    })
}

fn compaction(messages: &[Value]) -> Value {
    let time = "2026-07-27T12:34:56.123456+00:00";
    json!({"$type": "compaction", "createdAt": time, "messages": messages})
}

fn state(entries: &[Value]) -> SessionState {
    let state = json!({"schemaVersion": "2.0.0", "data": {
        "conversationHistory": entries,
        "terminalResults": {},
        "completionReceipts": {},
    }});
    SessionState::from_json(state.as_object().unwrap().clone()).unwrap()
}

fn texts(state: &SessionState) -> Vec<String> {
    let messages = history::load(state).unwrap();
    messages
        .iter()
        .map(agent_framework_core::types::Message::text)
        .collect()
}

#[test]
fn provider_replays_compaction_but_not_error_response_async() {
    let state = state(&[
        entry("errorResponse", "failed", &[text("assistant", "error")]),
        compaction(&[text("assistant", "summary")]),
    ]);
    assert_eq!(texts(&state), ["summary"]);
}

#[test]
fn provider_does_not_replay_metadata_only_request_envelopes_async() {
    let state = state(&[
        entry("request", "old", &[message("user", &json!([]))]),
        entry("response", "old", &[text("assistant", "old response")]),
    ]);
    assert_eq!(texts(&state), ["old response"]);
}

#[test]
fn provider_persists_but_does_not_replay_metadata_only_responses_async() {
    let mut empty = message("assistant", &json!([]));
    empty["messageId"] = json!("metadata-only");
    empty["additionalProperties"] = json!({"status": "complete"});
    let messages = [empty.clone(), text("assistant", "old response")];
    let state = state(&[entry("response", "old", &messages)]);
    assert_eq!(texts(&state), ["old response"]);
    let saved = &state.json()["data"]["conversationHistory"][0]["messages"];
    assert_eq!(saved[0], empty);
}

/// A message that the model does not get still has its number, so the name of the next one stays the same.
#[test]
fn provider_migrates_ids_before_replay_filtering_async() {
    let reasoning = json!([{"$type": "reasoning", "text": "reasoning"}]);
    let answer = [
        message("assistant", &json!([])),
        text("assistant", "old response"),
        message("assistant", &reasoning),
    ];
    let state = state(&[
        entry("request", "old", &[text("user", "old request")]),
        entry("response", "old", &answer),
        entry("errorResponse", "failed", &[text("assistant", "error")]),
        compaction(&[text("assistant", "summary")]),
    ]);
    let messages = history::load(&state).unwrap();
    let ids: Vec<_> = messages.iter().map(|one| one.message_id.clone()).collect();
    let ids: Vec<_> = ids.iter().flatten().map(String::as_str).collect();
    assert_eq!(
        ids,
        [
            "durable_request_old_0",
            "durable_response_old_1",
            "durable_compaction_2026-07-27T12:34:56.123456+00:00_0",
        ]
    );
    assert_eq!(texts(&state), ["old request", "old response", "summary"]);
}
