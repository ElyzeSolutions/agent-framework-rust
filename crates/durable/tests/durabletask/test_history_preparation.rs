//! When two messages are the same one for the conversation.

use agent_framework_core::types::Message;
use agent_framework_durable::state::message_identity;
use agent_framework_durable::{DurableRunRequest, SessionState};
use serde_json::{Value, json};

/// The name of a message by its content, as the state has it.
pub fn digest(message: &Value) -> String {
    let request = json!({
        "message": "", "correlationId": "c0", "contextMessages": [message], "contextMessageIds": ["one"],
    });
    let request = DurableRunRequest::from_json(request).unwrap();
    let mut state = SessionState::new();
    let new = state.new_messages(&request).unwrap();
    state.note(&new, |_| true).unwrap();
    assert_eq!(state.new_messages(&request).unwrap().json().len(), 0);
    let digests = &state.json()["data"]["pythonIngestion"]["messages"]["one"];
    digests[0].as_str().unwrap().to_owned()
}

#[test]
fn test_forward_compatible_fields_participate_in_ingestion_identity() {
    for place in ["message", "content", "nested"] {
        let with = |revision: u8| {
            let mut raw = json!({
                "role": "user", "message_id": "public", "contents": [{"type": "text", "text": "same"}],
            });
            let target = match place {
                "message" => &mut raw,
                "content" => &mut raw["contents"][0],
                _ => {
                    let call = json!({
                        "type": "function_call", "call_id": "call", "name": "lookup", "arguments": "{}",
                    });
                    raw["contents"] = json!([
                        {"type": "function_approval_request", "id": "approval", "function_call": call},
                    ]);
                    &mut raw["contents"][0]["function_call"]
                }
            };
            target["future"] = json!({"revision": revision});
            raw
        };
        assert_ne!(digest(&with(1)), digest(&with(2)), "{place}");
        assert_eq!(digest(&with(1)), digest(&with(1)));
    }
}

/// A sender can leave out what has its usual value.
#[test]
fn test_known_input_defaults_keep_existing_fingerprint() {
    let raw = json!({"role": "user", "contents": [{"type": "text", "text": "same"}]});
    let message = Message::user("same");
    let identity = message_identity(&message).unwrap();
    assert_eq!(digest(&raw), identity);
    assert_eq!(digest(&json!(message)), identity);
}
