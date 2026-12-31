//! What retention measures.

use agent_framework_core::telemetry::metrics::retention::{
    ALL, METER, RECLAIMED_BYTES, REMOVED_ENTRIES, REMOVED_MESSAGES,
};
use agent_framework_core::telemetry::{Amount, Metric};
use agent_framework_core::types::Error;
use agent_framework_durable::retention::Removed;
use agent_framework_durable::{Retention, SessionState, StateBudget};
use agent_framework_testkit::{Recorder, Recording};
use chrono::{DateTime, TimeDelta, Utc};
use serde_json::{Value, json};

use crate::entity::{at, text};

/// Ten old turns, and this many messages that went before.
fn state(gone: i64) -> SessionState {
    let day: DateTime<Utc> = at(0) - TimeDelta::days(1);
    let entry = |kind: &str, turn: usize, role: &str| {
        let content = json!({"$type": "text", "text": "x".repeat(400)});
        json!({
            "$type": kind, "correlationId": format!("c{turn}"), "createdAt": text(day),
            "messages": [{"role": role, "contents": [content]}],
        })
    };
    let turns = (0..10).flat_map(|turn| {
        [
            entry("request", turn, "user"),
            entry("response", turn, "assistant"),
        ]
    });
    let state = json!({"schemaVersion": "2.0.0", "data": {
        "conversationHistory": turns.collect::<Vec<Value>>(),
        "terminalResults": {}, "completionReceipts": {},
        "truncation": {
            "evictedMessageCount": gone, "firstEvictedAt": text(at(-20)), "lastEvictedAt": text(at(-10)),
        },
    }});
    SessionState::from_json(state.as_object().unwrap().clone()).unwrap()
}

fn enforce(recorder: &Recording, state: &mut SessionState) -> Result<Removed, Error> {
    let telemetry = recorder.telemetry(&[]).unwrap();
    let rules = Retention::new().with_budget(StateBudget::Bytes(4_000));
    rules.enforce_in(&telemetry, state, 0, None, at(0))
}

fn amounts(recorder: &Recording, metric: &Metric) -> Vec<Amount> {
    let measured = recorder.measured(metric).into_iter();
    measured.map(|one| one.amount).collect()
}

#[test]
fn shared_meter_and_instrument_names_match_python_contract() {
    assert_eq!(METER, "agent_framework.durabletask");
    let names = [
        "evaluations",
        "budget",
        "state.size",
        "removed_messages",
        "removed_entries",
        "reclaimed_bytes",
        "capacity_failures",
        "write_attempts",
        "operations",
    ];
    assert_eq!(
        ALL.map(|metric| metric.name),
        names.map(|name| format!("durable.retention.{name}"))
    );
}

#[test]
fn bounded_cumulative_evidence_does_not_narrow_attempt_telemetry() {
    let recorder = Recorder::start();
    let expected = enforce(&recorder, &mut state(1)).unwrap().oldest;
    recorder.clear();
    let mut state = state(i64::MAX - i64::try_from(expected).unwrap());
    assert_eq!(enforce(&recorder, &mut state).unwrap().oldest, expected);
    let count = &state.json()["data"]["truncation"]["evictedMessageCount"];
    assert_eq!(*count, i64::MAX);
    let removed = Amount::Count(expected as u64);
    assert_eq!(amounts(&recorder, &REMOVED_MESSAGES), [removed]);
}

#[test]
fn counter_overflow_is_atomic_and_does_not_report_removal_telemetry() {
    let recorder = Recorder::start();
    let mut state = state(i64::MAX);
    let before = state.clone();
    let error = enforce(&recorder, &mut state).unwrap_err();
    assert!(error.to_string().contains("Int64"));
    assert_eq!(state, before);
    for metric in [REMOVED_MESSAGES, REMOVED_ENTRIES, RECLAIMED_BYTES] {
        assert_eq!(amounts(&recorder, &metric), []);
    }
}
