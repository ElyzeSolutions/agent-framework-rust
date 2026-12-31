//! What the conversation keeps, where this version is different from Python.

use agent_framework_core::types::{AgentResponse, ContentKind, Message};
use agent_framework_durable::SessionState;
use agent_framework_durable::history::{TurnEnd, load, save};
use serde_json::{Value, json};

fn message(json: Value) -> Message {
    serde_json::from_value(json).unwrap()
}

/// Adds the answer of a turn to the conversation.
fn answer(state: &mut SessionState, turn: &str, new: Message) {
    let answer = AgentResponse {
        messages: vec![new],
        ..AgentResponse::default()
    };
    let mut messages = load(state).unwrap();
    messages.extend(answer.messages.iter().cloned());
    let end = TurnEnd {
        correlation_id: turn,
        answer: Some(&answer),
        now: "2026-01-01T00:00:00Z".parse().unwrap(),
    };
    save(state, &messages, end).unwrap();
}

/// The service wants the reasoning back together with the result, so an open call keeps it. Python drops it.
#[test]
fn an_open_call_keeps_its_reasoning() {
    let mut state = SessionState::new();
    let open = json!({"type": "message", "role": "assistant", "contents": [
        {"type": "text_reasoning", "text": "why"},
        {"type": "function_call", "call_id": "c", "name": "lookup", "arguments": "{}"},
    ]});
    answer(&mut state, "one", message(open));
    let has_thought = |state: &SessionState| {
        let messages = load(state).unwrap();
        let mut contents = messages.iter().flat_map(|message| &message.contents);
        contents.any(|content| matches!(content.kind, ContentKind::Reasoning(_)))
    };
    assert!(has_thought(&state));
    let result = json!({"type": "message", "role": "tool", "contents": [
        {"type": "function_result", "call_id": "c", "result": "done"},
    ]});
    answer(&mut state, "two", message(result));
    assert!(!has_thought(&state));
}
