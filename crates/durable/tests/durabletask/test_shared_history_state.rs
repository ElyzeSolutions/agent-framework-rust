//! The state as Python writes it.

use agent_framework_core::types::{
    AgentResponse, Content, ContentKind, ErrorContent, Message, Role,
};
use agent_framework_durable::state::{StoredResponse, message_identity};
use agent_framework_durable::{DurableRunRequest, SavedState, SessionState};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::time::Duration;

use crate::state::{at, empty, finished, map, noon};

const MINUTE: Duration = Duration::from_mins(1);

fn profile() -> Value {
    json!({"profile": "agent-framework-python.history-identity", "version": 1})
}

fn canonical() -> Value {
    json!({
        "schemaVersion": "2.0.0",
        "unknownRoot": {"deep": {"aliases": [null, false, 0, -0.0, "e\u{301}😀", u64::MAX, {"leaf": [[], {}, "keep"]}]}},
        "data": {
            "conversationHistory": [
                {
                    "$type": "request", "correlationId": "seed", "createdAt": "2026-09-17T00:00:00Z",
                    "messages": [{
                        "role": "user", "messageId": "public-id", "pythonHistoryId": "private-id",
                        "pythonHistoryIdentity": profile(),
                        "unknownMessage": {"persist": [false, 0]},
                        "contents": [
                            {"$type": "text", "text": "question"},
                            {"$type": "data", "uri": "https://example.invalid/corpus.png", "mediaType": "image/png", "unknownMedia": {"corpus": true}},
                            {"$type": "unknown", "content": {"deep": [null, false, 0, -0.0, "", [], {}, {"n": u64::MAX}]}},
                        ],
                    }],
                    "orchestrationId": "orch-seed", "responseType": "json",
                    "responseSchema": {"type": "object", "properties": {"answer": {"type": "string"}}},
                    "unknownRequest": {"preserve": "request"},
                },
                {
                    "$type": "response", "correlationId": "seed", "createdAt": "2026-09-17T00:00:01Z",
                    "messages": [{"role": "assistant", "messageId": "answer-public", "contents": [{"$type": "text", "text": "answer"}]}],
                    "usage": {"inputTokenCount": i64::MAX, "extensionData": {"provider": null}, "unknownUsage": false},
                    "unknownResponse": {"preserve": [false, 0]},
                },
            ],
            "terminalResults": {}, "completionReceipts": {},
            "session": {"type": "session", "session_id": "s", "state": {"provider": {"keep": [null, false, 0]}}, "unknownSession": 1},
            "pythonIngestion": {
                "profile": "agent-framework-python.ingestion", "version": 1,
                "messages": {"seen": ["0".repeat(64)], "marker": null},
            },
            "unknownData": {"keep": true},
        },
    })
}

fn state(raw: Value) -> SessionState {
    SessionState::from_json(map(raw)).unwrap()
}

fn said(text: &str) -> StoredResponse {
    StoredResponse::new(&AgentResponse::new(vec![Message::assistant(text)]), None).unwrap()
}

#[test]
fn test_message_identity_uses_canonical_full_message_json() {
    let read = |json: Value| -> Message { serde_json::from_value(json).unwrap() };
    let original = read(json!({
        "type": "message", "role": "assistant", "message_id": "custom-id", "author_name": "author",
        "contents": [{"type": "function_call", "call_id": "call", "name": "lookup", "arguments": {"b": 2, "a": 1}}],
        "additional_properties": {"nested": {"z": "world", "a": 1}},
    }));
    let reordered = read(json!({
        "additional_properties": {"nested": {"a": 1, "z": "world"}},
        "contents": [{"arguments": {"a": 1, "b": 2}, "name": "lookup", "call_id": "call", "type": "function_call"}],
        "author_name": "author", "message_id": "custom-id", "role": "assistant", "type": "message",
    }));
    let identity = message_identity(&original).unwrap();
    assert_eq!(message_identity(&reordered).unwrap(), identity);
    let again: Message = serde_json::from_str(&serde_json::to_string(&original).unwrap()).unwrap();
    assert_eq!(message_identity(&again).unwrap(), identity);
    // Python writes the keys in order, without spaces and with all letters as they are.
    let canonical = r#"{"additional_properties":{"nested":{"a":1,"z":"world"}},"author_name":"author","contents":[{"additional_properties":{},"arguments":{"a":1,"b":2},"call_id":"call","name":"lookup","type":"function_call"}],"message_id":"custom-id","role":"assistant","type":"message"}"#;
    let digest = Sha256::digest(canonical.as_bytes());
    let digest = digest
        .iter()
        .fold(String::new(), |text, byte| text + &format!("{byte:02x}"));
    assert_eq!(identity, digest);
}

#[test]
fn test_public_and_internal_ids_roundtrip_without_changing_public_message_id() {
    let state = state(canonical());
    let entry = state.entries().next().unwrap();
    let message = entry.stored_messages().next().unwrap();
    assert_eq!(message.message_id(), Some("public-id"));
    assert_eq!(message.history_id(), Some("private-id"));
    let core = message.message().unwrap();
    assert_eq!(core.message_id.as_deref(), Some("public-id"));
}

#[test]
fn test_recognized_identity_profile_rejects_malformed_internal_ids() {
    let ids = [
        json!(null),
        json!(false),
        json!(0),
        json!(""),
        json!(" \t"),
        json!([]),
        json!({}),
    ];
    for id in ids {
        let mut raw = canonical();
        raw["data"]["conversationHistory"][0]["messages"][0]["pythonHistoryId"] = id.clone();
        let error = SessionState::from_json(map(raw)).unwrap_err();
        assert!(error.message().contains("pythonHistoryId"), "{id}: {error}");
    }
}

#[test]
fn test_parse_history_entries_roundtrips_and_preserves_internal_ids_across_json_cold_reload() {
    let raw = canonical()["data"]["conversationHistory"].clone();
    let text = serde_json::to_string(state(canonical()).json()).unwrap();
    let cold = SavedState::from_text(&text).unwrap().writable().unwrap();
    let entries: Vec<_> = cold.entries().map(|entry| entry.json().clone()).collect();
    assert_eq!(serde_json::to_value(entries).unwrap(), raw);
}

#[test]
fn test_private_state_roundtrips_canonical_fixture_with_media_session_and_ingestion() {
    let raw = canonical();
    let state = state(raw.clone());
    assert_eq!(Value::from(state.json().clone()), raw);
    let session = state.session().cloned().map(Value::Object);
    assert_eq!(session.as_ref(), Some(&raw["data"]["session"]));
    let again = SavedState::from_text(&raw.to_string()).unwrap();
    assert_eq!(again.json(), state.json());
}

#[test]
fn test_legacy_state_reads_but_prepare_for_write_rejects_canonical_private_writer() {
    for version in ["1.0.0", "1.1.0", "1.2.0"] {
        let mut raw = empty(version);
        raw["data"]["conversationHistory"] = json!([{
            "$type": "response", "correlationId": "legacy", "createdAt": "2026-09-17T00:00:00Z",
            "messages": [{"role": "assistant", "contents": [{"$type": "text", "text": "legacy result"}]}],
        }]);
        let saved = SavedState::from_json(raw).unwrap();
        let SavedState::Legacy(old) = &saved else {
            panic!("{version} is an older version");
        };
        let answer = old.response("legacy").unwrap().unwrap();
        assert_eq!(answer.text(), "legacy result");
        let error = saved.writable().unwrap_err();
        assert!(error.message().contains("Legacy state is read-only"));
    }
}

#[test]
fn test_record_response_duplicate_ignores_replacement_and_preserves_raw_maps_and_history_identity()
{
    for (is_gone, outcome) in [(false, "succeeded"), (false, "failed"), (true, "succeeded")] {
        let mut state = state(finished(outcome, true, is_gone));
        let before = state.clone();
        // Neither the answer nor the time counts for a turn that is known.
        let is_new = state.record(
            "c",
            &said("other"),
            Duration::ZERO,
            at("1990-01-01T00:00:00Z"),
        );
        assert!(!is_new.unwrap());
        assert_eq!(state, before);
    }
}

fn check_no_outcome(response: &AgentResponse) {
    let mut state = state(canonical());
    let before = state.clone();
    let response = StoredResponse::new(response, None).unwrap();
    let error = state.record("new", &response, MINUTE, noon()).unwrap_err();
    assert!(
        error.message().contains("known invocation outcome"),
        "{error}"
    );
    assert_eq!(state, before);
}

#[test]
fn test_record_response_rejects_acknowledgement_outcomes_without_mutation() {
    for status in ["accepted", "already_completed"] {
        let mut response = AgentResponse::new(vec![Message::assistant("pending")]);
        response
            .additional_properties
            .insert("durable_status".to_owned(), status.into());
        check_no_outcome(&response);
    }
}

#[test]
fn test_record_response_rejects_response_expired_error_without_inventing_completion() {
    let error = ErrorContent {
        message: Some("expired".to_owned()),
        error_code: Some("response_expired".to_owned()),
        ..ErrorContent::default()
    };
    let error = Message::new(
        Role::ASSISTANT,
        vec![Content::new(ContentKind::Error(error))],
    );
    check_no_outcome(&AgentResponse::new(vec![error]));
}

#[test]
fn test_expire_responses_is_noop_before_deadline_and_preserves_unknown_metadata() {
    let mut state = state(finished("succeeded", true, false));
    let before = state.clone();
    assert_eq!(state.expire(noon()).unwrap(), 0);
    assert_eq!(state, before);
}

#[test]
fn test_try_get_agent_response_prefers_canonical_mailbox_result_without_rewriting_state() {
    let mut raw = finished("succeeded", true, false);
    raw["data"]["conversationHistory"] = json!([{
        "$type": "response", "correlationId": "c", "createdAt": "2026-09-16T11:00:00Z",
        "messages": [{"role": "assistant", "contents": [{"$type": "text", "text": "stale transcript"}]}],
    }]);
    let state = state(raw);
    let answer = state.response("c", noon()).unwrap().unwrap();
    assert_eq!(answer.text(), "canonical result");
}

#[test]
fn test_prepare_for_write_rejects_opaque_python_ingestion_shadow_on_current_schema() {
    let mut raw = finished("succeeded", true, false);
    raw["data"]["pythonIngestion"] = json!({"profile": "foreign", "version": 9});
    let mut state = state(raw);
    let before = state.clone();
    let request = json!({
        "message": "", "correlationId": "new", "contextMessageIds": ["one"],
        "contextMessages": [{"role": "user", "contents": [{"type": "text", "text": "hi"}]}],
    });
    let request = DurableRunRequest::from_json(request).unwrap();
    // Without these notes a message could run twice.
    let error = state.new_messages(&request).unwrap_err();
    assert!(error.to_string().contains("opaque"), "{error}");
    let new = SessionState::new().new_messages(&request).unwrap();
    state.note(&new, |_| true).unwrap_err();
    assert_eq!(state, before);
}
