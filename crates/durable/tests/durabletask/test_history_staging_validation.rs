//! Metadata of answers and messages in the conversation.

use agent_framework_core::types::{Message, UsageDetails};
use agent_framework_durable::SessionState;
use serde_json::{Value, json};

use crate::history::{answer, loaded, names, properties, rows, turn};
use crate::retention::now;

const TIME: &str = "2026-09-18T01:02:03.123456789+00:00";

#[test]
fn test_json_response_metadata_keeps_history_policy_and_detached_timestamp_fallback() {
    for time in [None, Some("not-a-timestamp"), Some(TIME)] {
        let metadata = json!({"": {"values": [null, false, 0, 0.0]}});
        let mut answer = answer("answer");
        answer.created_at = time.map(str::to_owned);
        answer.additional_properties = metadata.as_object().cloned().unwrap();
        let usage = json!({"fraction": 0.25, "output_token_count": 2, "provider": {"n": [false]}});
        answer.usage_details = Some(serde_json::from_value::<UsageDetails>(usage).unwrap());
        let mut state = SessionState::new();
        turn(&mut state, Vec::new(), &answer);
        let entry = state.entries().last().unwrap();
        let wire = Value::Object(entry.json().clone());
        assert_eq!(wire["$type"], "response");
        assert_eq!(wire["extensionData"].to_string(), metadata.to_string());
        let usage = json!({
            "outputTokenCount": 2, "extensionData": {"fraction": 0.25, "provider": {"n": [false]}},
        });
        assert_eq!(wire["usage"], usage);
        if time == Some(TIME) {
            assert_eq!(wire["createdAt"], TIME);
        } else {
            assert_eq!(crate::state::at(entry.created_at().unwrap()), now());
        }
    }
}

#[test]
fn test_generic_request_keeps_json_metadata_blank_keys_and_fractional_usage() {
    let metadata =
        json!({"": {"values": [null, false, 0, 0.0]}, "usage": {"input_token_count": 0.25}});
    let mut message = Message::user("request");
    message.additional_properties = metadata.as_object().cloned().unwrap();
    let mut state = SessionState::new();
    turn(&mut state, vec![message], &answer("done"));
    let saved = &rows(&state)[0]["extensionData"];
    assert_eq!(saved.to_string(), metadata.to_string());
    assert_eq!(names(&state)[0], "durable_request_current_0_0");
    assert_eq!(properties(&loaded(&state)[0]), metadata);
}
