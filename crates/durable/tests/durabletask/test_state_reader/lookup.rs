//! Finding the answer of a turn.

use agent_framework_core::types::{AgentResponse, ContentKind, ErrorContent, JsonMap, Role};
use agent_framework_durable::SessionState;
use serde_json::{Value, json};

use crate::state::{at, empty, finished, noon, opaque, read, refused, small_values};

const OUTCOMES: [&str; 2] = ["succeeded", "failed"];

fn response(state: &SessionState, id: &str) -> AgentResponse {
    state.response(id, noon()).unwrap().unwrap()
}

fn payload(raw: &mut Value) -> &mut Value {
    &mut raw["data"]["terminalResults"]["c"]["response"]
}

fn errors(response: &AgentResponse) -> Vec<&ErrorContent> {
    let contents = response
        .messages
        .iter()
        .flat_map(|message| &message.contents);
    let errors = contents.filter_map(|content| match &content.kind {
        ContentKind::Error(error) => Some(error),
        _ => None,
    });
    errors.collect()
}

fn check_available(response: &AgentResponse, outcome: &str) {
    let properties = &response.additional_properties;
    let status = properties.get("durable_status");
    assert_eq!(
        status,
        (outcome == "failed").then(|| json!("error")).as_ref()
    );
    if let Some(found) = properties.get("durable_outcome") {
        assert_eq!(found, outcome);
    }
}

fn check_expired(response: &AgentResponse, outcome: &str) {
    let expected = json!({
        "durable_status": "already_completed", "correlation_id": "c", "durable_outcome": outcome,
    });
    assert_eq!(
        Value::from(response.additional_properties.clone()),
        expected
    );
    assert_eq!(response.messages.len(), 1);
    assert_eq!(response.messages[0].role, Role::SYSTEM);
    assert_eq!(
        errors(response)[0].error_code.as_deref(),
        Some("response_expired")
    );
}

fn unchanged(state: &SessionState, raw: &Value) {
    assert_eq!(state.json(), raw.as_object().unwrap());
}

#[test]
fn test_missing_lookup_never_uses_transcript_and_count_means_entries() {
    let mut raw = empty("2.0.0");
    raw["data"]["conversationHistory"] = json!([
        {"$type": "response", "correlationId": "c", "messages": [
            {"role": "assistant", "contents": [{"$type": "text", "text": "transcript only"}]},
            {"role": "assistant", "contents": []},
        ]},
        {"$type": "compaction"},
    ]);
    let state = read(&raw);
    assert_eq!(state.message_count(), 2);
    for id in ["c", "C"] {
        assert_eq!(state.response(id, noon()).unwrap(), None);
    }
}

#[test]
fn test_available_results_use_canonical_outcome_and_not_transcript() {
    for outcome in OUTCOMES {
        for has_end in [false, true] {
            let mut raw = finished(outcome, has_end, false);
            raw["data"]["conversationHistory"] = json!([{"$type": "response", "correlationId": "c",
                "messages": [{"role": "assistant", "contents": []}]}]);
            let state = read(&raw);
            let response = response(&state, "c");
            assert_eq!(response.messages[0].text(), "canonical result");
            check_available(&response, outcome);
            if outcome == "failed" {
                assert_eq!(response.additional_properties["correlation_id"], "c");
                let error = errors(&response)[0];
                assert_eq!(error.error_code.as_deref(), Some("provider_failure"));
                assert!(
                    error
                        .error_details
                        .as_ref()
                        .unwrap()
                        .contains("not_a_constructor")
                );
            }
            unchanged(&state, &raw);
        }
    }
}

#[test]
fn test_unavailable_receipts_never_resurrect_transcript() {
    for outcome in OUTCOMES {
        for has_end in [false, true] {
            let mut raw = finished(outcome, has_end, true);
            raw["data"]["conversationHistory"] = json!([{"$type": "response", "correlationId": "c",
                "messages": [{"role": "assistant", "contents": [{"$type": "text", "text": "stale"}]}]}]);
            let state = read(&raw);
            check_expired(&response(&state, "c"), outcome);
            unchanged(&state, &raw);
        }
    }
}

#[test]
fn test_logical_expiry_is_exact_and_never_prunes_raw() {
    let cases = [
        ("2026-09-16T12:00:00Z", "2026-09-16T11:59:59.999999Z", false),
        ("2026-09-16T12:00:00Z", "2026-09-16T12:00:00Z", true),
        ("2026-09-16T17:30:00+05:30", "2026-09-16T12:00:00Z", true),
        (
            "2026-09-16T12:00:00.000000000000000000000000000001Z",
            "2026-09-16T12:00:00Z",
            false,
        ),
        (
            "2026-09-16T12:00:00.123456000000000000000000000001Z",
            "2026-09-16T12:00:00.123456Z",
            false,
        ),
        (
            "2026-09-16T12:00:00.123456000000000000000000000001Z",
            "2026-09-16T12:00:00.123457Z",
            true,
        ),
    ];
    for outcome in OUTCOMES {
        for (end, now, is_over) in cases {
            let mut raw = finished(outcome, true, false);
            raw["data"]["terminalResults"]["c"]["resultExpiresAt"] = end.into();
            raw["data"]["completionReceipts"]["c"]["resultExpiresAt"] = end.into();
            let state = read(&raw);
            let response = state.response("c", at(now)).unwrap().unwrap();
            if is_over {
                check_expired(&response, outcome);
            } else {
                assert_eq!(response.messages[0].text(), "canonical result");
                check_available(&response, outcome);
            }
            unchanged(&state, &raw);
        }
    }
}

#[test]
fn test_live_receipt_overrides_provider_delivery_hints_only_in_projection() {
    for outcome in OUTCOMES {
        for hint in ["accepted", "already_completed"] {
            let mut raw = finished(outcome, false, false);
            let other = if outcome == "failed" {
                "succeeded"
            } else {
                "failed"
            };
            payload(&mut raw)["extensionData"] =
                json!({"durable_status": hint, "durable_outcome": other, "provider": opaque()});
            let state = read(&raw);
            let response = response(&state, "c");
            check_available(&response, outcome);
            assert_eq!(response.additional_properties["durable_outcome"], outcome);
            assert_eq!(response.additional_properties["provider"], opaque());
            unchanged(&state, &raw);
        }
    }
}

#[test]
fn test_live_failed_receipt_overrides_provider_expired_error() {
    for (code, expected) in [
        ("provider_failure", "provider_failure"),
        ("response_expired", "agent_error"),
    ] {
        let mut raw = finished("failed", false, false);
        raw["data"]["terminalResults"]["c"]["error"]["code"] = code.into();
        payload(&mut raw)["messages"][0]["contents"].as_array_mut().unwrap().push(json!({
            "$type": "error", "errorCode": "response_expired", "message": "Provider failure, not delivery expiry.",
        }));
        payload(&mut raw)["extensionData"] =
            json!({"durable_status": "already_completed", "durable_outcome": "succeeded"});
        let state = read(&raw);
        let response = response(&state, "c");
        check_available(&response, "failed");
        assert_eq!(errors(&response)[0].error_code.as_deref(), Some(expected));
        unchanged(&state, &raw);
    }
}

#[test]
fn test_succeeded_conflicting_failure_evidence_rejected_without_profile_activation() {
    for code in [None, Some("response_expired"), Some("failure")] {
        let mut raw = finished("succeeded", false, false);
        if let Some(code) = code {
            let contents = &mut payload(&mut raw)["messages"][0]["contents"];
            contents
                .as_array_mut()
                .unwrap()
                .push(json!({"$type": "error", "errorCode": code}));
        } else {
            payload(&mut raw)["extensionData"] = json!({"durable_status": "error"});
        }
        assert!(refused(&raw).contains("succeeded terminal result conflicts"));
    }
}

#[test]
fn test_tool_error_does_not_change_succeeded_invocation() {
    let mut raw = finished("succeeded", false, false);
    let tool = json!({"role": "tool", "contents": [{"$type": "error", "errorCode": "tool_error"}]});
    payload(&mut raw)["messages"]
        .as_array_mut()
        .unwrap()
        .push(tool);
    check_available(&response(&read(&raw), "c"), "succeeded");
}

#[test]
fn test_falsey_structured_values_preserve_presence_and_type() {
    let stored = |raw: &Value| read(raw).result("c").unwrap().unwrap();
    let mut raw = finished("succeeded", false, false);
    assert_eq!(stored(&raw).value(), None);
    for value in small_values() {
        payload(&mut raw)["value"] = value.clone();
        let found = stored(&raw).value().unwrap().to_string();
        assert_eq!(found, value.to_string());
        unchanged(&read(&raw), &raw);
    }
}

fn set_profile(raw: &mut Value, place: &str) {
    let payload = payload(raw);
    if place == "continuation" {
        payload["continuationToken"] = json!("bnVsbA==");
        payload["pythonContinuationEncoding"] = json!({"profile": "agent-framework-python.continuation", "version": 1, "format": "json"});
        return;
    }
    let node = match place {
        "response" => payload,
        "message" => &mut payload["messages"][0],
        _ => &mut payload["messages"][0]["contents"][0],
    };
    node["pythonCoreFields"] =
        json!({"profile": "agent-framework-python.core-fields", "version": 1, "fields": null});
}

#[test]
fn test_native_profiles_stay_inert_until_a_live_targeted_lookup() {
    for has_end in [false, true] {
        for place in ["response", "message", "content", "continuation"] {
            let mut raw = finished("succeeded", has_end, false);
            set_profile(&mut raw, place);
            let common = json!({
                "correlationId": "other", "outcome": "succeeded", "completedAt": "2026-09-16T11:00:00Z",
            });
            let (mut result, mut receipt) = (common.clone(), common);
            result["response"] = json!({"messages": []});
            receipt["resultState"] = json!("available");
            raw["data"]["terminalResults"]["other"] = result;
            raw["data"]["completionReceipts"]["other"] = receipt;
            let state = read(&raw);
            assert_eq!(state.response("missing", noon()).unwrap(), None);
            assert_eq!(response(&state, "other").messages, []);
            let late = state.response("c", at("2026-09-16T13:00:00Z"));
            if has_end {
                check_expired(&late.unwrap().unwrap(), "succeeded");
            } else {
                late.unwrap_err();
            }
            state.response("c", noon()).unwrap_err();
            unchanged(&state, &raw);
        }
    }
}

#[test]
fn test_native_error_projection_cannot_reclassify_a_succeeded_receipt() {
    let mut raw = finished("succeeded", false, false);
    payload(&mut raw)["messages"][0]["contents"].as_array_mut().unwrap().push(json!({
        "$type": "unknown",
        "content": {"type": "error", "error_code": "native_failure", "message": "Native profile error."},
        "pythonContentEncoding": {"profile": "agent-framework-python.content", "version": 1},
    }));
    let state = read(&raw);
    assert_eq!(state.response("missing", noon()).unwrap(), None);
    let error = state.response("c", noon()).unwrap_err().to_string();
    assert!(error.contains("succeeded terminal result conflicts"));
    unchanged(&state, &raw);
}

#[test]
fn test_foreign_continuation_tokens_are_not_resumable_core_tokens() {
    for token in ["", "AQID", "AP8B", "eyJmb3JlaWduIjpmYWxzZX0="] {
        let mut raw = finished("succeeded", false, false);
        payload(&mut raw)["continuationToken"] = token.into();
        payload(&mut raw)["pythonContinuationEncoding"] =
            json!({"profile": "foreign", "version": 99});
        let state = read(&raw);
        assert_eq!(response(&state, "c").continuation_token, None);
        unchanged(&state, &raw);
    }
}

#[test]
fn test_public_lookup_identifiers_are_validated() {
    let state = SessionState::new();
    for id in [
        String::new(),
        " ".into(),
        "id\n".into(),
        "id\u{85}".into(),
        "x".repeat(257),
    ] {
        state.response(&id, noon()).unwrap_err();
    }
}

#[test]
fn test_public_lookup_identifiers_are_exact_not_trimmed_or_case_folded() {
    for id in ["Case", "case", " padded ", &"x".repeat(256), "😀"] {
        let mut raw = finished("succeeded", false, false);
        for field in ["terminalResults", "completionReceipts"] {
            let mut record = raw["data"][field]["c"].take();
            record["correlationId"] = id.into();
            raw["data"][field] = JsonMap::from_iter([(id.to_owned(), record)]).into();
        }
        let state = read(&raw);
        assert_eq!(response(&state, id).text(), "canonical result");
        for other in ["missing", "CASE", "padded"] {
            assert_eq!(state.response(other, noon()).unwrap(), None);
        }
    }
}
