//! The limits of the state. The values of a state are plain data from the start, so nothing converts them.

use agent_framework_core::types::Result;
use agent_framework_declarative::{Record, StateLimits, Value, WorkflowState};
use serde_json::{Value as Json, json};

fn with_limits(limits: StateLimits) -> Result<WorkflowState> {
    WorkflowState::with_limits(Record::new(), limits)
}

/// The smallest limits of one kind that an empty state fits into, and some more.
fn room(limit: fn(StateLimits, usize) -> StateLimits, more: usize) -> StateLimits {
    let smallest = (0..1000).find(|size| with_limits(limit(StateLimits::default(), *size)).is_ok());
    limit(StateLimits::default(), smallest.unwrap() + more)
}

fn set(limits: StateLimits, value: Json) -> Result<()> {
    with_limits(limits)?.set("Local.a", Value::from(value))
}

fn nested(levels: usize) -> Value {
    (0..levels).fold("leaf".into(), |value, _| Value::Table(vec![value]))
}

#[test]
fn test_state_depth_is_checked_before_copy_and_engine_dispatch() {
    let mut json = with_limits(StateLimits::default()).unwrap().to_json();
    json.insert("Local".to_owned(), json!({"unused": nested(65).to_json()}));
    let error = WorkflowState::from_json(&json, StateLimits::default()).unwrap_err();
    assert_eq!(error.to_string(), "PowerFx state exceeds the depth budget");
}

#[test]
fn test_budget_boundaries() {
    // The value is on the second level.
    let limits = StateLimits::default().depth(4);
    set(limits, json!([[0]])).unwrap();
    let error = set(limits, json!([[[0]]])).unwrap_err();
    assert!(error.to_string().contains("depth"));
    // One name and three values.
    let limits = room(StateLimits::nodes, 4);
    set(limits, json!([0, 1])).unwrap();
    let error = set(limits, json!([0, 1, 2])).unwrap_err();
    assert!(error.to_string().contains("node"));
    // The name of the variable has one character.
    let limits = room(StateLimits::characters, 5);
    set(limits, json!({"ab": "cd"})).unwrap();
    let error = set(limits, json!({"ab": "cde"})).unwrap_err();
    assert!(error.to_string().contains("text size"));
}

#[test]
fn test_shared_values_count_at_each_emitted_occurrence() {
    let limits = room(StateLimits::nodes, 6);
    set(limits, json!([[1], [1]])).unwrap();
    let error = set(limits, json!([[1], [1], [1]])).unwrap_err();
    assert!(error.to_string().contains("node budget"));
}

#[test]
fn test_conversion_preserves_normal_data() {
    let value = json!({"message": {"role": "user", "score": 1.25}, "7": [null, true]});
    let mut state = with_limits(StateLimits::default()).unwrap();
    state.set("Local.a", &value).unwrap();
    assert_eq!(state.get("Local.a").unwrap().to_json(), value);
}

#[test]
fn test_validated_snapshot_preserves_copy_isolation() {
    let mut state = with_limits(StateLimits::default()).unwrap();
    state.set("Local.items", vec![1, 2]).unwrap();
    let mut snapshot = state.to_json();
    snapshot["Local"]["items"] = json!([1, 2, 3]);
    assert_eq!(state.get("Local.items"), Some(&vec![1, 2].into()));
    let restored = WorkflowState::from_json(&snapshot, StateLimits::default()).unwrap();
    assert_eq!(restored.get("Local.items"), Some(&vec![1, 2, 3].into()));
}

#[test]
fn test_budget_resets_between_conversions() {
    let mut state = with_limits(room(StateLimits::nodes, 3)).unwrap();
    for value in 1..50 {
        state.set("Local.a", vec![value]).unwrap();
    }
    assert_eq!(state.get("Local.a"), Some(&vec![49].into()));
}

#[test]
fn test_symbol_logging_does_not_format_state_values() {
    let mut state = with_limits(StateLimits::default()).unwrap();
    state.set("Local.record", "secret-value").unwrap();
    let shown = format!("{state:?}");
    assert!(shown.contains("record"), "{shown}");
    assert!(!shown.contains("secret-value"), "{shown}");
}

#[test]
fn test_state_write_rejection_preserves_previous_value() {
    let mut state = with_limits(StateLimits::default().depth(5)).unwrap();
    state.set("Local.value", "before").unwrap();
    let error = state.set("Local.value", nested(4)).unwrap_err();
    assert!(error.to_string().contains("depth budget"));
    assert_eq!(state.get("Local.value"), Some(&"before".into()));
}
