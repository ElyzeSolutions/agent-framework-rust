//! A state of an old program and the proofs of its deployment.

use std::time::Duration;

use agent_framework_core::types::{Message, Result};
use agent_framework_durable::SessionState;
use agent_framework_durable::state::{Migration, OldTurns, snapshot_digest};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};

use crate::state::{at, map};

pub const OLD: &str = "2024-01-01T00:00:00+00:00";
pub const COMPLETED_AT: &str = "2024-01-02T03:04:05.123456789Z";
pub const SESSION: &str = "dafx-agent:original-session";
pub const OLD_VERSIONS: [&str; 3] = ["1.0.0", "1.1.0", "1.2.0"];

pub fn now() -> DateTime<Utc> {
    at("2026-09-09T12:00:00Z")
}

pub fn entry(kind: &str, correlation: &str, message_id: &str) -> Value {
    let role = if kind == "request" {
        "user"
    } else {
        "assistant"
    };
    let mut entry = json!({
        "$type": kind,
        "createdAt": OLD,
        "messages": [{
            "role": role,
            "messageId": message_id,
            "contents": [{"$type": "text", "text": "retained portion"}],
        }],
    });
    if kind != "compaction" {
        entry["correlationId"] = correlation.into();
    }
    entry
}

/// One turn "done" that failed.
pub fn source() -> Value {
    json!({
        "schemaVersion": "1.1.0",
        "data": {"conversationHistory": [
            entry("request", "done", "custom-id"),
            entry("errorResponse", "done", "answer-id"),
        ]},
    })
}

pub fn digest(source: &Value) -> String {
    snapshot_digest(&map(source.clone()))
}

/// What the old deployment knows about a turn.
pub fn result(correlation: &str, outcome: &str) -> Value {
    let mut result = json!({
        "correlationId": correlation,
        "outcome": outcome,
        "completedAt": COMPLETED_AT,
        "response": {
            "createdAt": OLD,
            "messages": [{
                "role": "assistant",
                "contents": [{"$type": "text", "text": "original result"}],
            }],
        },
    });
    if outcome == "failed" {
        result["error"] =
            json!({"code": "provider_error", "message": "Original invocation failed."});
    }
    result
}

pub fn failed(correlation: &str) -> Value {
    result(correlation, "failed")
}

pub fn turns(source: &Value, results: &[Value]) -> Value {
    json!({
        "sourceDigest": digest(source),
        "evidenceId": "completion-journal-1",
        "complete": true,
        "results": results,
    })
}

/// A message with the id that a workflow gives.
pub fn message(position: u32, producer: &str, text: &str) -> Message {
    let message = json!({
        "type": "message", "role": "user", "author_name": "author",
        "message_id": format!("wf_{producer}_{position}"),
        "contents": [{
            "type": "text", "text": text,
            "additional_properties": {"nested": {"labels": ["original"]}},
        }],
        "additional_properties": {"nested": {"labels": ["message"]}},
    });
    serde_json::from_value(message).unwrap()
}

/// The message in the request of [`source`].
pub fn custom(text: &str) -> Message {
    let mut message = Message::user(text);
    message.message_id = Some("custom-id".into());
    message
}

pub fn place(producer: &str, position: u32) -> Value {
    json!({"producer": producer, "position": position})
}

pub fn inputs(source: &Value, messages: &[Message], positions: Option<Value>) -> Value {
    let mut evidence = json!({
        "sourceDigest": digest(source),
        "evidenceId": "operator-journal-1",
        "complete": true,
        "messages": messages,
    });
    if let Some(positions) = positions {
        evidence["messagePositions"] = positions;
    }
    evidence
}

pub fn migration() -> Migration {
    Migration::new(SESSION, "migration-1", "transfer-1")
        .with_delivery_window(Duration::from_secs(60))
}

/// A migration with the proof of the only turn.
pub fn proven(source: &Value) -> Migration {
    migration().with_turns(OldTurns::Proven(turns(source, &[failed("done")])))
}

pub fn apply(source: &Value, migration: &Migration) -> Result<SessionState> {
    let state = migration.apply(&map(source.clone()), &digest(source), now())?;
    // A new program reads what this one wrote.
    let text = json!(state.json()).to_string();
    let read = agent_framework_durable::SavedState::from_text(&text)?.writable()?;
    assert_eq!(read, state);
    Ok(state)
}

/// The data of the new state.
pub fn data(source: &Value, migration: &Migration) -> Value {
    json!(apply(source, migration).unwrap().json())["data"].clone()
}

#[track_caller]
pub fn refused(source: &Value, migration: &Migration) -> String {
    let error = apply(source, migration).err();
    error.expect("nobody refused it").to_string()
}

/// The notes about the messages that the agent took.
pub fn known(data: &Value) -> Value {
    data["pythonIngestion"]["messages"].clone()
}

/// A state with these entries.
pub fn with_history(history: Value) -> Value {
    let mut state = crate::state::empty("1.1.0");
    state["data"]["conversationHistory"] = history;
    state
}

/// An entry of the turn "done" with these contents of one message.
pub fn answer(kind: &str, contents: Value) -> Value {
    let mut entry = entry(kind, "done", "answer-id");
    entry["messages"][0]["contents"] = contents;
    entry
}

/// A migration with the proof of these turns.
pub fn with_turns(source: &Value, results: &[Value]) -> Migration {
    migration().with_turns(OldTurns::Proven(turns(source, results)))
}

/// The end of the time for the old answers, one minute after [`now`].
pub const END: &str = "2026-09-09T12:01:00+00:00";

pub fn with_end(mut result: Value) -> Value {
    result["resultExpiresAt"] = END.into();
    result
}
