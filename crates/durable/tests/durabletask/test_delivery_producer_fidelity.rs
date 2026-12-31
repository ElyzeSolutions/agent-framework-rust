//! The answer in the state is exactly the one that the run gave.

use std::time::Duration;

use agent_framework_durable::SessionState;
use agent_framework_durable::state::StoredResponse;
use serde_json::{Value, json};

use crate::state::{map, noon};

const PROFILE: &str = "agent-framework-python.core-fields";

fn record(stored: &StoredResponse) -> Value {
    let mut state = SessionState::new();
    let window = Duration::from_mins(1);
    assert!(state.record("new", stored, window, noon()).unwrap());
    let data = &state.json()["data"];
    let (result, receipt) = (
        &data["terminalResults"]["new"],
        &data["completionReceipts"]["new"],
    );
    assert_eq!(result["outcome"], "succeeded");
    assert_eq!(receipt["resultState"], "available");
    for name in ["correlationId", "completedAt", "resultExpiresAt"] {
        assert_eq!(result[name], receipt[name]);
    }
    result["response"].clone()
}

#[test]
fn test_staging_preserves_attached_core_nulls_and_future_fields_without_mutation() {
    let core = json!({"type": "agent_response", "messages": [{
        "type": "message", "role": "assistant", "future": null,
        "contents": [{"type": "function_result", "call_id": "call", "result": null, "future": null}],
    }]});
    let stored = StoredResponse::from_core(map(core)).unwrap();
    let wire = record(&stored);
    let extras = json!({"profile": PROFILE, "version": 1, "fields": {"future": null}});
    let message = &wire["messages"][0];
    assert_eq!(message["pythonCoreFields"], extras);
    let content = &message["contents"][0];
    assert_eq!(content["pythonCoreFields"], extras);
    // Null is a value here, and not a missing field.
    assert_eq!(content.get("result"), Some(&Value::Null));
}

#[test]
fn test_unattached_null_content_keeps_canonical_core_omission() {
    let response = json!({"messages": [{
        "role": "assistant", "contents": [{"type": "function_result", "call_id": "call"}],
    }]});
    let response = serde_json::from_value(response).unwrap();
    let wire = record(&StoredResponse::new(&response, None).unwrap());
    let content = &wire["messages"][0]["contents"][0];
    assert_eq!(content["$type"], "functionResult");
    assert_eq!(content.get("result"), None);
}

#[test]
fn test_loaded_opaque_shared_response_keeps_its_original_shadow_and_value_encoding() {
    let raw = json!({
        "messages": [{
            "role": "assistant", "createdAt": "2026-09-19T11:00:00.123456789Z", "future": null,
            "contents": [
                {"$type": "text", "text": "original", "future": null},
                {"$type": "unknown", "content": {"type": "foreign", "data": [null, false, 0]}},
            ],
        }],
        "value": {"answer": 7},
        "pythonCoreFields": {"profile": PROFILE, "version": 1, "fields": {"_durable_value_by_name": true}},
        "continuationToken": "AQID",
        "pythonContinuationEncoding": {"profile": "foreign", "version": 99},
        "extensionData": {"provider": [null, false, 0]},
        "future": {"keep": [null, false, 0, 0.0]},
    });
    let stored = StoredResponse::from_json(map(raw.clone())).unwrap();
    assert_eq!(record(&stored).to_string(), raw.to_string());
    assert!(stored.response().unwrap().continuation_token.is_none());
}
