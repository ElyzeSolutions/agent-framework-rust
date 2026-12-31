//! Recording an answer, finding it again and removing it when its time is over.

use std::time::Duration;

use agent_framework_core::types::AgentResponse;
use agent_framework_durable::SessionState;
use agent_framework_durable::state::StoredResponse;
use chrono::{DateTime, TimeDelta, Utc};
use serde_json::{Value, json};

use crate::state::{at, map, opaque, read, refused, small_values};

const NOW: &str = "2026-09-17T12:00:00.123456Z";
const COMPLETED: &str = "2026-09-17T10:00:00.000000000000000000000001Z";
const DEADLINE: &str = "2026-09-17T17:30:00.123456+05:30";
const MINUTE: Duration = Duration::from_secs(60);

fn now() -> DateTime<Utc> {
    at(NOW)
}

fn root() -> Value {
    json!({
        "schemaVersion": "2.0.0",
        "unknownRoot": opaque(),
        "data": {
            "conversationHistory": [{
                "$type": "response",
                "correlationId": "history-only",
                "messages": [{"role": "assistant", "contents": [{"$type": "text", "text": "not a mailbox"}]}],
                "unknownHistory": [false, 0],
            }],
            "session": {"type": "not_a_constructor", "state": {"opaque": [false, 0, -0.0, null]}},
            "historyBinding": {"profile": "foreign", "version": 999},
            "unknownData": ["", [], {}, false, 0, 0.0],
            "terminalResults": {"c": {
                "correlationId": "c",
                "outcome": "succeeded",
                "completedAt": COMPLETED,
                "resultExpiresAt": DEADLINE,
                "unknownResult": {"keep": [false, 0, 0.0]},
                "response": {
                    "messages": [{
                        "role": "assistant", "authorName": "provider", "messageId": "message-c",
                        "contents": [
                            {"$type": "text", "text": "retained answer", "unknownContent": {"keep": null}},
                            {"$type": "unknown", "content": {"$runtimeType": "inert.Content", "flag": false}},
                        ],
                    }],
                    "value": {"nested": [null, false, 0, -0.0, "", [], {}]},
                    "continuationToken": "AQID",
                    "usage": {"inputTokenCount": i64::MAX, "unknownUsage": false},
                    "extensionData": {"provider": {"flag": false}},
                    "unknownResponse": {"keep": [false, 0]},
                },
            }},
            "completionReceipts": {"c": {
                "correlationId": "c",
                "outcome": "succeeded",
                "completedAt": COMPLETED,
                "resultExpiresAt": DEADLINE,
                "resultState": "available",
                "unknownReceipt": {"keep": [false, 0, 0.0]},
            }},
        },
    })
}

fn set_deadline(raw: &mut Value, end: Option<&str>) {
    for name in ["terminalResults", "completionReceipts"] {
        let record = raw["data"][name]["c"].as_object_mut().unwrap();
        match end {
            Some(end) => record.insert("resultExpiresAt".into(), end.into()),
            None => record.remove("resultExpiresAt"),
        };
    }
}

fn gone(raw: &Value, clock: &str) -> Value {
    let mut raw = raw.clone();
    raw["data"]["terminalResults"]
        .as_object_mut()
        .unwrap()
        .remove("c");
    raw["data"]["completionReceipts"]["c"]["resultState"] = json!("unavailable");
    raw["data"]["completionReceipts"]["c"]["resultUnavailableAt"] = json!(clock);
    raw
}

fn payload() -> Value {
    json!({
        "messages": [{"role": "assistant", "contents": [{"$type": "text", "text": "new answer"}]}],
        "createdAt": "2026-09-17T09:00:00.123456789+01:00",
        "value": null,
        "extensionData": {"provider": {"flag": false, "zero": 0}},
        "unknownResponse": {"nested": [null, false, 0, -0.0, "", [], {}]},
    })
}

fn stored(payload: Value) -> StoredResponse {
    StoredResponse::from_json(map(payload)).unwrap()
}

fn empty_answer() -> StoredResponse {
    stored(json!({"messages": []}))
}

fn text(state: &SessionState) -> String {
    Value::from(state.json().clone()).to_string()
}

fn check_expired(response: Option<AgentResponse>, outcome: &str) {
    let expected = json!({"durable_status": "already_completed", "correlation_id": "c", "durable_outcome": outcome});
    assert_eq!(
        Value::from(response.unwrap().additional_properties),
        expected
    );
}

#[test]
fn test_stage_response_adds_one_canonical_pair_without_rewriting_other_json() {
    for kind in ["success", "non-tool-error", "status-error", "tool-error"] {
        let mut payload = payload();
        if kind.ends_with("l-error") {
            let role = if kind == "tool-error" {
                "tool"
            } else {
                "system"
            };
            payload["messages"].as_array_mut().unwrap().push(json!({"role": role, "contents": [
                {"$type": "error", "errorCode": "provider_failure", "message": "Provider failed."},
            ]}));
        }
        if kind == "status-error" {
            payload["extensionData"]["durable_status"] = json!("error");
        }
        let mut state = read(&root());
        assert!(
            state
                .record("new", &stored(payload.clone()), MINUTE, now())
                .unwrap()
        );

        let is_failed = matches!(kind, "non-tool-error" | "status-error");
        let mut receipt = json!({
            "correlationId": "new",
            "outcome": if is_failed { "failed" } else { "succeeded" },
            "completedAt": "2026-09-17T12:00:00.123456+00:00",
            "resultExpiresAt": "2026-09-17T12:01:00.123456+00:00",
        });
        let mut result = receipt.clone();
        result["response"] = payload;
        match kind {
            "non-tool-error" => {
                result["error"] =
                    json!({"code": "provider_failure", "message": "Provider failed."});
            }
            "status-error" => {
                result["error"] =
                    json!({"code": "agent_error", "message": "The agent invocation failed."});
            }
            _ => {}
        }
        receipt["resultState"] = json!("available");
        let mut expected = root();
        expected["data"]["terminalResults"]["new"] = result;
        expected["data"]["completionReceipts"]["new"] = receipt;
        assert_eq!(state, read(&expected), "{kind}");
    }
}

#[test]
fn test_non_result_delivery_status_cannot_create_a_completion() {
    for status in ["accepted", "already_completed"] {
        let mut state = read(&root());
        let answer = stored(json!({"messages": [], "extensionData": {"durable_status": status}}));
        let error = state.record("new", &answer, MINUTE, now()).unwrap_err();
        assert!(error.to_string().contains("known invocation outcome"));
        assert_eq!(state, read(&root()));
    }
}

#[test]
fn test_staging_and_lookup_preserve_value_presence_and_json_types() {
    for value in small_values().into_iter().map(Some).chain([None]) {
        let mut payload = payload();
        match &value {
            Some(value) => payload["value"] = value.clone(),
            None => drop(payload.as_object_mut().unwrap().remove("value")),
        }
        let mut state = read(&root());
        state
            .record(
                "new",
                &stored(payload.clone()),
                Duration::from_secs(1),
                now(),
            )
            .unwrap();
        assert_eq!(
            state.response("new", now()).unwrap().unwrap().text(),
            "new answer"
        );
        let result = state.result("new").unwrap().unwrap();
        assert_eq!(result.value(), value.as_ref());
        assert_eq!(
            Value::from(result.into_json()).to_string(),
            payload.to_string()
        );
    }
}

#[test]
fn test_duplicate_is_a_detached_noop_before_response_window_or_clock_inspection() {
    let mut available = root();
    set_deadline(&mut available, Some("9999-12-31T23:59:59Z"));
    for (raw, is_available) in [
        (available, true),
        (root(), false),
        (gone(&root(), NOW), false),
    ] {
        let mut state = read(&raw);
        // This answer and this window are wrong for a new turn. Nobody looks at them.
        let answer =
            stored(json!({"messages": [], "extensionData": {"durable_status": "accepted"}}));
        assert!(!state.record("c", &answer, Duration::ZERO, now()).unwrap());
        assert_eq!(text(&state), text(&read(&raw)));
        if !is_available {
            check_expired(state.response("c", now()).unwrap(), "succeeded");
        }
    }
}

#[test]
fn test_malformed_later_record_rejects_the_whole_operation_without_partial_mutation() {
    let mut raw = root();
    for name in ["terminalResults", "completionReceipts"] {
        let mut bad = raw["data"][name]["c"].clone();
        bad["correlationId"] = json!("later");
        if name == "terminalResults" {
            bad["response"] = json!({"messages": [{"role": "not-a-role"}]});
        }
        raw["data"][name]["later"] = bad;
    }
    assert!(refused(&raw).contains("role"));
}

#[test]
fn test_new_completion_requires_positive_integer_seconds() {
    let mut state = read(&root());
    state
        .record("new", &empty_answer(), Duration::ZERO, now())
        .unwrap_err();
    assert_eq!(state, read(&root()));
}

#[test]
fn test_positive_window_overflow_cannot_partially_stage() {
    let mut state = read(&root());
    for (clock, window) in [
        (now(), Duration::MAX),
        (DateTime::<Utc>::MAX_UTC, Duration::from_secs(1)),
    ] {
        state
            .record("new", &empty_answer(), window, clock)
            .unwrap_err();
        assert_eq!(state, read(&root()));
    }
}

#[test]
fn test_stage_normalizes_offset_clock_before_elapsed_window_arithmetic() {
    for clock in [
        "2026-09-17T17:30:00.123456+05:30",
        "2026-09-17T05:00:00.123456-07:00",
    ] {
        let mut state = read(&root());
        state
            .record("new", &empty_answer(), MINUTE, at(clock))
            .unwrap();
        let result = &state.json()["data"]["terminalResults"]["new"];
        assert_eq!(result["completedAt"], "2026-09-17T12:00:00.123456+00:00");
        assert_eq!(
            result["resultExpiresAt"],
            "2026-09-17T12:01:00.123456+00:00"
        );
    }
}

#[test]
fn test_expiry_and_lookup_compare_exact_fractional_instants() {
    let late = "2026-09-17T12:00:00.123456000000000000000000000001Z";
    let cases = [
        (DEADLINE, "2026-09-17T12:00:00.123455Z", false),
        (DEADLINE, NOW, true),
        ("2026-09-17T05:00:00.123456-07:00", NOW, true),
        (late, NOW, false),
        (late, "2026-09-17T12:00:00.123457Z", true),
    ];
    for (end, clock, is_over) in cases {
        let mut raw = root();
        set_deadline(&mut raw, Some(end));
        let mut state = read(&raw);
        let response = state.response("c", at(clock)).unwrap();
        if is_over {
            check_expired(response, "succeeded");
            raw = gone(&raw, &clock.replace('Z', "+00:00"));
        } else {
            assert_eq!(response.unwrap().text(), "retained answer");
        }
        assert_eq!(state.expire(at(clock)).unwrap(), usize::from(is_over));
        assert_eq!(state, read(&raw));
    }
}

#[test]
fn test_expiry_retains_outcome_exact_original_timestamps_and_an_immutable_receipt() {
    for outcome in ["succeeded", "failed"] {
        let mut raw = root();
        for name in ["terminalResults", "completionReceipts"] {
            raw["data"][name]["c"]["outcome"] = json!(outcome);
            if outcome == "failed" && name == "terminalResults" {
                raw["data"][name]["c"]["error"] =
                    json!({"code": "failure", "message": "Original failure."});
            }
            let mut forever = raw["data"][name]["c"].clone();
            forever["correlationId"] = json!("forever");
            forever.as_object_mut().unwrap().remove("resultExpiresAt");
            raw["data"][name]["forever"] = forever;
        }
        let mut state = read(&raw);
        assert_eq!(state.expire(now()).unwrap(), 1);
        let expected = read(&gone(&raw, "2026-09-17T12:00:00.123456+00:00"));
        assert_eq!(state, expected);
        let tomorrow = now() + TimeDelta::days(1);
        check_expired(state.response("c", tomorrow).unwrap(), outcome);
        assert_eq!(state.expire(tomorrow).unwrap(), 0);
        assert_eq!(state, expected);
    }
}

#[test]
fn test_validation_and_expiry_never_decode_even_recognized_but_unloadable_profiles() {
    for is_due in [false, true] {
        let mut raw = root();
        if !is_due {
            set_deadline(&mut raw, None);
        }
        let response = &mut raw["data"]["terminalResults"]["c"]["response"];
        response["continuationToken"] = json!("bnVsbA==");
        response["pythonContinuationEncoding"] = json!({"profile": "agent-framework-python.continuation", "version": 1, "format": "json"});
        response["pythonCoreFields"] =
            json!({"profile": "agent-framework-python.core-fields", "version": 1, "fields": []});
        let mut state = read(&raw);
        assert_eq!(state.expire(now()).unwrap(), usize::from(is_due));
        if is_due {
            check_expired(state.response("c", now()).unwrap(), "succeeded");
        }
    }
}

#[test]
fn test_private_delivery_requires_exact_declared_v2_not_a_legacy_or_future_revision() {
    let versions = [
        json!(null),
        json!(false),
        json!(2),
        json!("2.0.1"),
        json!("2.0.0+build"),
    ];
    for version in versions {
        let mut raw = root();
        raw["schemaVersion"] = version;
        SessionState::from_json(map(raw)).unwrap_err();
    }
    let old = json!({"schemaVersion": "1.1.0", "data": {"conversationHistory": []}});
    SessionState::from_json(map(old)).unwrap_err();
}

#[test]
fn test_unsupported_discriminators_and_known_field_types_are_not_opaque_extensions() {
    let message = "/data/terminalResults/c/response/messages/0";
    let cases = [
        (
            "/data/completionReceipts/c/outcome".to_owned(),
            json!("pending"),
        ),
        (
            "/data/completionReceipts/c/resultState".to_owned(),
            json!("future-availability"),
        ),
        (
            "/data/conversationHistory/0/$type".to_owned(),
            json!("future-entry"),
        ),
        (format!("{message}/role"), json!("future-role")),
        (
            format!("{message}/contents/0/$type"),
            json!("future-content"),
        ),
        ("/data/terminalResults".to_owned(), json!([])),
    ];
    for (path, value) in cases {
        let mut raw = root();
        *raw.pointer_mut(&path).unwrap() = value;
        refused(&raw);
    }
}

#[test]
fn test_lookup_uses_only_exact_mailbox_identity_and_detaches_consumer_metadata() {
    let mut raw = root();
    set_deadline(&mut raw, None);
    let state = read(&raw);
    for id in ["history-only", "C"] {
        assert_eq!(state.response(id, now()).unwrap(), None);
    }
    let mut response = state.response("c", now()).unwrap().unwrap();
    response.additional_properties.clear();
    assert_eq!(state, read(&raw));
}

#[test]
fn test_delivery_operations_reject_noncanonical_root_shapes_without_repair() {
    for raw in [
        json!(null),
        json!(false),
        json!([]),
        json!({"schemaVersion": "2.0.0", "data": []}),
    ] {
        refused(&raw);
    }
    SessionState::from_json(map(json!({}))).unwrap_err();
}

#[test]
fn test_stage_and_lookup_reject_invalid_correlation_identifiers() {
    let mut state = read(&root());
    for id in ["", " ", "c\0", &"c".repeat(257)] {
        state
            .record(id, &empty_answer(), MINUTE, now())
            .unwrap_err();
        state.response(id, now()).unwrap_err();
        assert_eq!(state, read(&root()));
    }
}
