//! The name of a message that another program wrote in its own form.

use agent_framework_durable::SessionState;
use agent_framework_durable::history::load;
use serde_json::{Value, json};

use crate::history::{check_quiet, loaded};
use crate::state::{empty, map};

fn state(messages: &Value) -> SessionState {
    let mut raw = empty("2.0.0");
    raw["data"]["conversationHistory"] =
        json!([{"$type": "request", "correlationId": "seed", "messages": messages}]);
    SessionState::from_json(map(raw)).unwrap()
}

#[test]
fn test_opaque_identity_repair_rejects_before_mutating_any_message() {
    let foreign = json!({"profile": "other", "version": 1});
    let future = json!({"profile": "agent-framework-python.history-identity", "version": 2});
    let fields = ["pythonHistoryIdentity", "pythonHistoryId"];
    for identity in [foreign, future, json!(null), json!("text")] {
        for field in fields {
            for public in [None, Some("duplicate")] {
                let mut last =
                    json!({"role": "user", "contents": [{"$type": "text", "text": "foreign"}]});
                last[field] = identity.clone();
                if let Some(public) = public {
                    last["messageId"] = public.into();
                }
                let state = state(&json!([
                    {"role": "user", "contents": [{"$type": "text", "text": "anonymous repair first"}]},
                    {"role": "user", "messageId": "duplicate", "contents": []},
                    last,
                ]));
                let before = state.clone();
                let error = load(&state).unwrap_err();
                assert!(error.message().contains("opaque"), "{error}");
                assert_eq!(state, before);
            }
        }
    }
}

#[test]
fn test_unique_foreign_identity_and_high_precision_timestamp_survive_replay_and_flush() {
    let state = state(&json!([{
        "role": "user",
        "messageId": "unique",
        "createdAt": "2026-09-17T09:00:00.123456789+01:00",
        "pythonHistoryId": {"opaque": [null, false, 0]},
        "pythonHistoryIdentity": {"profile": "other", "version": 1},
        "contents": [{"$type": "text", "text": "message"}],
    }]));
    let messages = loaded(&state);
    assert_eq!(messages[0].message_id.as_deref(), Some("unique"));
    assert_eq!(messages[0].text(), "message");
    check_quiet(&state);
}
