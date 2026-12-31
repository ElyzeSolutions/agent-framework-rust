//! The token of a task that still works.

use agent_framework_a2a::TaskToken;
use agent_framework_core::types::{ContinuationToken, ErrorKind};
use serde_json::{Value, json};

fn read(json: Value) -> agent_framework_core::types::Result<TaskToken> {
    let token: ContinuationToken = serde_json::from_value(json).unwrap();
    TaskToken::try_from(&token)
}

fn token(task_id: &str) -> TaskToken {
    let (task_id, context_id) = (task_id.to_owned(), "ctx".to_owned());
    TaskToken {
        task_id,
        context_id,
    }
}

#[test]
fn to_bytes_with_valid_token_serializes_to_json_bytes() {
    let written = serde_json::to_value(ContinuationToken::from(token("task-456"))).unwrap();
    assert_eq!(written, json!({"task_id": "task-456", "context_id": "ctx"}));
}

#[test]
fn from_token_round_trip_preserves_task_id() {
    let mut token = token("task-roundtrip-123");
    for _ in 0..2 {
        let written = serde_json::to_vec(&ContinuationToken::from(token)).unwrap();
        token = read(serde_json::from_slice(&written).unwrap()).unwrap();
    }
    assert_eq!(token.task_id, "task-roundtrip-123");
    assert_eq!(token.context_id, "ctx");
}

fn is_refused(json: Value) {
    let error = read(json).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AgentInvalidRequest);
    assert!(error.message().contains("names no task"), "{error}");
}

#[test]
fn from_token_with_empty_data_throws_argument_exception() {
    is_refused(json!({}));
    is_refused(json!({"task_id": ""}));
}

#[test]
fn from_token_with_null_task_id_value_throws_json_exception() {
    is_refused(json!({"task_id": null}));
}

#[test]
fn from_token_with_missing_task_id_property_throws_exception() {
    is_refused(json!({"someOtherProperty": "value"}));
}

#[test]
fn from_token_with_valid_task_id_parses_task_id_correctly() {
    let token = read(json!({"task_id": "task-multi-prop"})).unwrap();
    assert_eq!(token.task_id, "task-multi-prop");
}
