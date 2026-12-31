//! A conversation that gets smaller.

use agent_framework_durable::{Retention, SessionState, StateBudget};
use chrono::{DateTime, TimeDelta, Utc};
use serde_json::{Value, json};

fn turn(id: &str, at: DateTime<Utc>) -> [Value; 2] {
    let entry = |kind: &str, role: &str| {
        let content = json!({"$type": "text", "text": "x".repeat(400)});
        json!({
            "$type": kind,
            "correlationId": id,
            "createdAt": at.to_rfc3339(),
            "messages": [{"role": role, "contents": [content]}],
        })
    };
    [entry("request", "user"), entry("response", "assistant")]
}

/// The clock of this worker is behind the one of the last worker. The state must stay one that everybody can read.
#[test]
fn auto_does_not_move_truncation_evidence_backward_when_clock_regresses() {
    let now: DateTime<Utc> = "2026-09-08T12:00:00Z".parse().unwrap();
    let later = |minutes| (now + TimeDelta::minutes(minutes)).to_rfc3339();
    let turns = (0..10).flat_map(|number| turn(&format!("c{number}"), now - TimeDelta::days(1)));
    let state = json!({"schemaVersion": "2.0.0", "data": {
        "conversationHistory": turns.collect::<Vec<_>>(),
        "terminalResults": {},
        "completionReceipts": {},
        "truncation": {
            "evictedMessageCount": 4,
            "firstEvictedAt": later(10),
            "lastEvictedAt": later(20),
        },
    }});
    let mut state = SessionState::from_json(state.as_object().unwrap().clone()).unwrap();
    let rules = Retention::new().with_budget(StateBudget::Bytes(4_000));
    let removed = rules.enforce(&mut state, 0, None, now).unwrap().oldest;
    assert!(removed > 0);
    let record = &state.json()["data"]["truncation"];
    assert_eq!(record["firstEvictedAt"], later(10));
    assert_eq!(record["lastEvictedAt"], later(20));
    assert_eq!(record["evictedMessageCount"], 4 + removed);
    SessionState::from_json(state.json().clone()).unwrap();
}
