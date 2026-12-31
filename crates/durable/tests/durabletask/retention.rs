//! Conversations for the tests of retention.

use agent_framework_core::types::{
    AgentResponse, Content, ContentKind, Error, FunctionCall, FunctionResult, McpCall, McpResult,
    Message, Role,
};
use agent_framework_durable::retention::{Removed, StateCapacityError};
use agent_framework_durable::{Retention, RetentionMode, SessionState, StateBudget};
use chrono::{DateTime, TimeDelta, Utc};
use serde_json::{Value, json};

use crate::state::{at, map};

pub fn now() -> DateTime<Utc> {
    at("2026-09-08T12:00:00.123456Z")
}

pub fn old() -> DateTime<Utc> {
    now() - TimeDelta::hours(1)
}

/// The size of the saved JSON.
pub fn size(state: &SessionState) -> u64 {
    json_size(&Value::Object(state.json().clone()))
}

pub fn json_size(value: &Value) -> u64 {
    value.to_string().len() as u64
}

pub fn text(id: &str, role: &str, text: &str) -> Value {
    json!({"role": role, "messageId": id, "contents": [{"$type": "text", "text": text}]})
}

/// Adds an entry with messages in the saved form.
pub fn push(
    state: &mut SessionState,
    kind: &str,
    turn: Option<&str>,
    at: DateTime<Utc>,
    messages: &[Value],
) {
    let mut entry = json!({"$type": kind, "createdAt": at.to_rfc3339(), "messages": messages});
    if let Some(turn) = turn {
        entry["correlationId"] = turn.into();
    }
    state.push(map(entry)).unwrap();
}

/// Adds an entry with messages of the framework.
pub fn respond(state: &mut SessionState, turn: &str, messages: impl Into<Vec<Message>>) {
    let response = AgentResponse {
        messages: messages.into(),
        ..AgentResponse::default()
    };
    state
        .add_response(turn, &response, at("2020-01-01T00:00:00Z"))
        .unwrap();
}

/// A request with its own name as its text.
pub fn request(state: &mut SessionState, name: &str) {
    push(
        state,
        "request",
        Some(name),
        at("2020-01-01T00:00:00Z"),
        &[text(name, "user", name)],
    );
}

/// Turns of one question and one answer, with a time for each turn.
pub fn turns(
    state: &mut SessionState,
    count: usize,
    chars: usize,
    time: impl Fn(usize) -> DateTime<Utc>,
) {
    for turn in 0..count {
        let id = format!("c{turn}");
        let question = text(&format!("u{turn}"), "user", &"u".repeat(chars));
        let answer = text(&format!("a{turn}"), "assistant", &"a".repeat(chars));
        push(state, "request", Some(&id), time(turn), &[question]);
        push(state, "response", Some(&id), time(turn), &[answer]);
    }
}

pub fn talk(count: usize) -> SessionState {
    let mut state = SessionState::new();
    turns(&mut state, count, 400, |_| old());
    state
}

/// A state after a change that the public interface does not have.
pub fn edit(state: &SessionState, change: impl FnOnce(&mut Value)) -> SessionState {
    let mut raw = Value::Object(state.json().clone());
    change(&mut raw);
    SessionState::from_json(map(raw)).unwrap()
}

/// The ids of all messages.
pub fn ids(state: &SessionState) -> Vec<String> {
    let messages = state.entries().flat_map(|entry| entry.stored_messages());
    messages
        .map(|message| message.message_id().unwrap_or_default().to_owned())
        .collect()
}

pub fn count(state: &SessionState) -> Value {
    state.json()["data"]["truncation"]["evictedMessageCount"].clone()
}

/// Removes the oldest messages of a state that is too large.
pub fn press(state: &mut SessionState, budget: u64, marks: (f64, f64)) -> Result<usize, Error> {
    let rules = Retention::new()
        .with_budget(StateBudget::Bytes(budget))
        .with_watermarks(marks.0, marks.1);
    rules
        .enforce(state, 0, None, now())
        .map(|removed| removed.oldest)
}

/// The same with the usual marks.
pub fn budget(state: &mut SessionState, budget: u64) -> Result<usize, Error> {
    press(state, budget, (0.85, 0.70))
}

/// It cannot get smaller, and nothing changed. Gives what must stay.
#[track_caller]
pub fn refused(state: &mut SessionState, budget: u64, marks: (f64, f64)) -> StateCapacityError {
    let before = state.clone();
    let error = press(state, budget, marks).unwrap_err();
    assert_eq!(*state, before);
    *StateCapacityError::of(&error).unwrap()
}

/// Removes what compaction hid. A second time nothing is left to remove.
pub fn prune(state: &mut SessionState) -> usize {
    let rules = Retention::new().with_mode(RetentionMode::FollowCompaction);
    let removed = rules.enforce(state, 0, None, now()).unwrap();
    let after = state.clone();
    assert_eq!(
        rules.enforce(state, 0, None, now()).unwrap(),
        Removed::default()
    );
    assert_eq!(*state, after);
    removed.hidden
}

/// The state without some messages, with the record about them. All entries of it hold nothing but messages.
pub fn without(state: &SessionState, gone: &[String]) -> Value {
    let mut raw = Value::Object(state.json().clone());
    let is_gone = |message: &Value| gone.iter().any(|id| message["messageId"] == **id);
    let history = raw["data"]["conversationHistory"].as_array_mut().unwrap();
    for entry in history.iter_mut() {
        entry["messages"]
            .as_array_mut()
            .unwrap()
            .retain(|message| !is_gone(message));
    }
    history.retain(|entry| entry["messages"] != json!([]));
    let now = "2026-09-08T12:00:00.123456+00:00";
    let record = &mut raw["data"]["truncation"];
    let before = record["evictedMessageCount"].as_u64().unwrap_or(0);
    record["evictedMessageCount"] = (before + gone.len() as u64).into();
    if record["firstEvictedAt"].is_null() {
        record["firstEvictedAt"] = now.into();
    }
    record["lastEvictedAt"] = now.into();
    raw
}

/// The smallest number of old messages that must go, found by trying each number.
pub fn smallest(state: &SessionState, target: u64, step: usize) -> (usize, Value) {
    let ids = ids(state);
    let old = &ids[..ids.len() - 2];
    (step..=old.len())
        .step_by(step)
        .map(|count| (count, without(state, &old[..count])))
        .find(|(_, state)| json_size(state) <= target)
        .unwrap()
}

pub const KINDS: [bool; 2] = [false, true];

fn message(role: Role, id: &str, kind: ContentKind) -> Message {
    let mut message = Message::new(role, vec![Content::new(kind)]);
    message.message_id = Some(id.to_owned());
    message
}

/// A call of a function here, or of a tool on a server of the model service.
pub fn call(is_hosted: bool, id: &str, call: &str, chars: usize) -> Message {
    let arguments = json!({"query": "x".repeat(chars)}).to_string();
    let kind = if is_hosted {
        ContentKind::McpCall(McpCall {
            call_id: call.to_owned(),
            tool_name: "lookup".to_owned(),
            server_name: Some("catalog".to_owned()),
            arguments: Some(arguments.into()),
        })
    } else {
        ContentKind::FunctionCall(FunctionCall {
            call_id: call.to_owned(),
            name: "lookup".to_owned(),
            arguments: Some(arguments.into()),
            ..FunctionCall::default()
        })
    };
    message(Role::ASSISTANT, id, kind)
}

pub fn result(is_hosted: bool, id: &str, call: &str) -> Message {
    if is_hosted {
        let result = McpResult {
            call_id: call.to_owned(),
            output: Some("done".into()),
        };
        message(Role::ASSISTANT, id, ContentKind::McpResult(result))
    } else {
        let result = FunctionResult {
            call_id: call.to_owned(),
            result: Some("done".into()),
            ..FunctionResult::default()
        };
        message(Role::TOOL, id, ContentKind::FunctionResult(result))
    }
}

/// Hides messages from the model, as compaction does.
pub fn hide<'a>(messages: impl IntoIterator<Item = &'a mut Message>) {
    for message in messages {
        message
            .additional_properties
            .insert("_excluded".to_owned(), true.into());
    }
}
