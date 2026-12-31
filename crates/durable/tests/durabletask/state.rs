//! Saved states for the tests of several files.

use agent_framework_core::types::JsonMap;
use agent_framework_durable::SessionState;
use chrono::{DateTime, Utc};
use serde_json::{Value, json};

pub const COMPLETED: &str = "2026-09-16T11:00:00Z";
pub const EXPIRES: &str = "2026-09-16T13:00:00Z";
pub const VERSIONS: [&str; 4] = ["1.0.0", "1.1.0", "1.2.0", "2.0.0"];

pub fn at(text: &str) -> DateTime<Utc> {
    text.parse().unwrap()
}

/// Noon between [`COMPLETED`] and [`EXPIRES`].
pub fn noon() -> DateTime<Utc> {
    at("2026-09-16T12:00:00Z")
}

pub fn map(value: Value) -> JsonMap {
    match value {
        Value::Object(map) => map,
        other => panic!("{other} is no object"),
    }
}

/// JSON that nobody may read or change.
pub fn opaque() -> Value {
    json!({
        "$runtimeType": "not.a.RuntimeType",
        "type": "not_a_constructor",
        "nested": [null, false, 0, -0.0, "", [], {}, u64::MAX, "e\u{301}😀"],
    })
}

/// Values that a careless program takes for "nothing".
pub fn small_values() -> Vec<Value> {
    vec![
        json!(null),
        json!(false),
        json!(0),
        json!(-0.0),
        json!(""),
        json!([]),
        json!({}),
        opaque(),
    ]
}

pub fn empty(version: &str) -> Value {
    if version == "2.0.0" {
        json!({"schemaVersion": version, "data": {
            "conversationHistory": [], "terminalResults": {}, "completionReceipts": {},
        }})
    } else {
        json!({"schemaVersion": version, "data": {"conversationHistory": []}})
    }
}

/// A state with one finished turn "c".
pub fn finished(outcome: &str, has_end: bool, is_gone: bool) -> Value {
    let mut raw = empty("2.0.0");
    let mut common = json!({"correlationId": "c", "outcome": outcome, "completedAt": COMPLETED});
    if has_end {
        common["resultExpiresAt"] = EXPIRES.into();
    }
    let mut receipt = common.clone();
    receipt["resultState"] = if is_gone { "unavailable" } else { "available" }.into();
    if is_gone {
        receipt["resultUnavailableAt"] = "2026-09-16T14:00:00Z".into();
    } else {
        let mut result = common;
        result["response"] = json!({"messages": [
            {"role": "assistant", "contents": [{"$type": "text", "text": "canonical result"}]},
        ]});
        if outcome == "failed" {
            result["error"] = json!({
                "code": "provider_failure", "message": "Original failure.", "details": opaque(),
            });
        }
        raw["data"]["terminalResults"]["c"] = result;
    }
    raw["data"]["completionReceipts"]["c"] = receipt;
    raw
}

pub fn read(raw: &Value) -> SessionState {
    SessionState::from_json(map(raw.clone())).unwrap()
}

/// The error of a state that must not be read.
pub fn refused(raw: &Value) -> String {
    let error = agent_framework_durable::SavedState::from_json(raw.clone()).unwrap_err();
    error.to_string()
}

/// A clock that always shows this time.
pub struct At(pub DateTime<Utc>);

impl agent_framework_core::Clock for At {
    fn now(&self) -> std::time::Instant {
        std::time::Instant::now()
    }

    fn wall(&self) -> std::time::SystemTime {
        self.0.into()
    }
}
