//! Reading a saved state, built from literal JSON.

mod corpus;
mod lookup;

use agent_framework_core::types::AgentResponse;
use agent_framework_durable::state::StoredResponse;
use agent_framework_durable::{SavedState, SessionState};
use serde_json::{Value, json};

use crate::state::{
    COMPLETED, VERSIONS, empty, finished, map, noon, opaque, read, refused, small_values,
};

fn counter_state(version: &str, field: &str, value: &Value) -> Value {
    let mut raw = empty(version);
    let data = &mut raw["data"];
    match field {
        "position" => data["ingestedPositions"] = json!({"producer": value}),
        "evicted" => {
            data["truncation"] = json!({
                "evictedMessageCount": value, "firstEvictedAt": COMPLETED, "lastEvictedAt": COMPLETED,
            });
        }
        field => {
            data["conversationHistory"] = json!([{"$type": "response", "messages": [
                {"role": "assistant", "contents": [{"$type": "usage", "usage": {field: value}}]},
            ]}]);
        }
    }
    raw
}

#[test]
fn test_shared_counter_int64_bounds_are_read_only() {
    let good = [
        json!(0),
        json!(1),
        json!(1.0),
        json!((1_i64 << 53) + 1),
        json!(i64::MAX),
    ];
    let bad = [
        json!(-1),
        json!(1_u64 << 63),
        json!(1e30),
        json!(true),
        json!(1.5),
        json!("1"),
    ];
    for version in VERSIONS {
        for field in [
            "inputTokenCount",
            "outputTokenCount",
            "totalTokenCount",
            "position",
            "evicted",
        ] {
            for value in &good {
                let raw = counter_state(version, field, value);
                if field == "evicted" && value == 0 {
                    refused(&raw);
                    continue;
                }
                let state = SavedState::from_json(raw.clone()).unwrap();
                assert_eq!(Value::from(state.json().clone()), raw);
            }
            for value in &bad {
                refused(&counter_state(version, field, value));
            }
            if version == "2.0.0" || field == "position" || field == "evicted" {
                refused(&counter_state(version, field, &Value::Null));
            }
        }
    }
}

#[test]
fn test_request_usage_is_opaque_in_all_versions() {
    for version in VERSIONS {
        let mut raw = empty(version);
        raw["data"]["conversationHistory"] =
            json!([{"$type": "request", "usage": {"totalTokenCount": u64::MAX}}]);
        let state = SavedState::from_json(raw.clone()).unwrap();
        assert_eq!(Value::from(state.json().clone()), raw);
    }
}

#[test]
fn test_entry_usage_bounds_cover_direct_state_loaders() {
    for version in VERSIONS {
        for value in [json!(-1), json!(1_u64 << 63), json!(true), json!(1.5)] {
            let mut raw = empty(version);
            raw["data"]["conversationHistory"] =
                json!([{"$type": "response", "usage": {"totalTokenCount": value}}]);
            assert!(refused(&raw).contains("usage"));
        }
    }
}

#[test]
fn test_version_dispatch_keeps_legacy_reads_separate_from_v2_writer() {
    for version in VERSIONS {
        let raw = empty(version);
        for state in [
            SavedState::from_json(raw.clone()),
            SavedState::from_text(&raw.to_string()),
        ] {
            let state = state.unwrap();
            assert_eq!(state.schema_version(), version);
            assert_eq!(matches!(state, SavedState::Current(_)), version == "2.0.0");
            assert_eq!(state.writable().is_ok(), version == "2.0.0");
        }
    }
    assert_eq!(SessionState::new().json()["schemaVersion"], "2.0.0");
}

#[test]
fn test_only_empty_object_deliberately_requests_fresh_state() {
    for state in [
        SavedState::from_json(json!({})),
        SavedState::from_text("{}"),
    ] {
        let state = state.unwrap().writable().unwrap();
        assert_eq!(state, SessionState::new());
        assert_eq!(state.message_count(), 0);
    }
}

#[test]
fn test_legacy_loader_still_accepts_existing_nullable_usage_counts() {
    for version in ["1.0.0", "1.1.0", "1.2.0"] {
        let raw = json!({"schemaVersion": version, "data": {"conversationHistory": [{
            "$type": "response",
            "correlationId": "legacy",
            "createdAt": COMPLETED,
            "messages": [{"role": "assistant", "contents": [{"$type": "text", "text": "legacy result"}]}],
            "usage": {"inputTokenCount": null, "outputTokenCount": 1, "totalTokenCount": null},
        }]}});
        for state in [
            SavedState::from_json(raw.clone()),
            SavedState::from_text(&raw.to_string()),
        ] {
            let SavedState::Legacy(state) = state.unwrap() else {
                panic!("version {version} is old");
            };
            let response = state.response("legacy").unwrap().unwrap();
            assert_eq!(response.text(), "legacy result");
            assert_eq!(
                response.usage_details.unwrap().get("output_token_count"),
                Some(1)
            );
        }
    }
}

#[test]
fn test_missing_invalid_and_future_versions_fail_closed() {
    let mut versions = vec![json!(null), json!(2), json!(false), json!({}), json!([])];
    versions.extend(["", "2", "2.0", "2.0.1", "1.3.0", "3.0.0"].map(Value::from));
    for version in versions {
        assert!(refused(&json!({"schemaVersion": version, "data": {}})).contains("schemaVersion"));
    }
    assert!(refused(&json!({"data": {}})).contains("schemaVersion"));
}

#[test]
fn test_non_object_and_malformed_json_roots_fail() {
    for raw in [json!(null), json!([]), json!(0), json!(false)] {
        refused(&raw);
    }
    for text in ["null", "[]", "0", "\"state\"", "", "{invalid"] {
        SavedState::from_text(text).unwrap_err();
    }
}

#[test]
fn test_all_version_envelopes_require_object_data() {
    for version in VERSIONS {
        refused(&json!({"schemaVersion": version}));
        for data in [json!(null), json!(false), json!([]), json!("data")] {
            refused(&json!({"schemaVersion": version, "data": data}));
        }
    }
}

#[test]
fn test_view_constructor_rejects_legacy_state() {
    let error = SessionState::from_json(map(json!({"schemaVersion": "1.1.0", "data": {}})));
    assert!(
        error
            .unwrap_err()
            .to_string()
            .contains("requires schemaVersion 2.0.0")
    );
}

#[test]
fn test_v2_requires_all_canonical_collections_without_private_layout_conversion() {
    for field in [
        "conversationHistory",
        "terminalResults",
        "completionReceipts",
    ] {
        let mut raw = finished("succeeded", false, false);
        let data = raw["data"].as_object_mut().unwrap();
        data.remove(field);
        data.insert(
            "responseMailbox".into(),
            json!({"c": {"type": "agent_response", "messages": []}}),
        );
        data.insert(
            "completedCorrelations".into(),
            json!({"c": {"completedAt": COMPLETED}}),
        );
        assert!(refused(&raw).contains(field));
    }
}

#[test]
fn test_unknown_history_profiles_and_session_payloads_are_inert_json() {
    for profile in small_values() {
        let mut raw = finished("succeeded", false, false);
        raw["data"]["historyBinding"] = profile.clone();
        raw["data"]["session"] = json!({"$runtimeType": "inert", "payload": profile});
        let contents =
            &mut raw["data"]["terminalResults"]["c"]["response"]["messages"][0]["contents"];
        let unknown = json!({"$type": "unknown", "content": profile});
        contents.as_array_mut().unwrap().push(unknown);
        let state = read(&raw);
        let response = state.response("c", noon()).unwrap().unwrap();
        let content = response.messages[0].contents.last().unwrap();
        assert_eq!(content.additional_properties["content"], profile);
        assert_eq!(response.user_input_requests().count(), 0);
        assert_eq!(Value::from(state.json().clone()), raw);
    }
}

#[test]
fn test_nonfinite_unknown_values_fail_before_export_or_lookup() {
    let text = finished("succeeded", false, false).to_string();
    for number in ["NaN", "Infinity", "-Infinity", "1e999"] {
        let text = text.replacen(
            '{',
            &format!("{{\"future\": {{\"nested\": [{number}]}},"),
            1,
        );
        SavedState::from_text(&text).unwrap_err();
    }
}

#[test]
fn test_malformed_shared_response_envelopes_are_not_reinterpreted() {
    let core = json!({"messages": [
        {"role": "assistant", "contents": [{"type": "text", "text": "Core is not shared wire"}]},
    ]});
    for payload in [
        json!({}),
        json!({"messages": null}),
        json!({"messages": {}}),
        core,
    ] {
        let mut raw = finished("succeeded", false, false);
        raw["data"]["terminalResults"]["c"]["response"] = payload;
        refused(&raw);
    }
}

#[test]
fn test_entire_snapshot_is_validated_before_any_lookup() {
    let refuse = |change: fn(&mut Value)| {
        let mut raw = finished("succeeded", true, false);
        change(&mut raw["data"]);
        refused(&raw);
    };
    refuse(|data| data["completionReceipts"]["c"]["outcome"] = json!("failed"));
    refuse(|data| data["completionReceipts"]["c"]["correlationId"] = json!("different"));
    refuse(|data| data["terminalResults"] = json!({}));
    refuse(|data| {
        data["completionReceipts"]["c"]["resultState"] = json!("unavailable");
        data["completionReceipts"]["c"]["resultUnavailableAt"] = json!("2026-09-16T14:00:00Z");
    });
    refuse(|data| data["completionReceipts"]["c"]["completedAt"] = json!("2026-09-16T11:00:01Z"));
    refuse(|data| {
        data["completionReceipts"]["c"]["resultExpiresAt"] =
            json!("2026-09-16T13:00:00.000000000000000000000000000001Z");
    });
}

#[test]
fn test_terminal_public_identifiers_reject_invalid_values() {
    for field in ["responseId", "agentId", "finishReason", "extensionData"] {
        for id in [
            String::new(),
            " ".into(),
            "id\n".into(),
            "id\u{85}".into(),
            "x".repeat(257),
        ] {
            let mut raw = finished("succeeded", false, false);
            let value = if field == "extensionData" {
                json!({id: null})
            } else {
                json!(id)
            };
            raw["data"]["terminalResults"]["c"]["response"][field] = value;
            refused(&raw);
        }
    }
}

#[test]
fn test_complete_snapshot_detaches_input_exports_projections_and_synthesized_error_details() {
    let mut raw = finished("failed", false, false);
    let result = &mut raw["data"]["terminalResults"]["c"];
    result["future"] = opaque();
    result["response"]["value"] = opaque();
    result["response"]["createdAt"] = json!("2026-09-16T12:00:00.123456789123456789Z");
    result["response"]["continuationToken"] = json!("AP8B");
    result["response"]["usage"] =
        json!({"inputTokenCount": i64::MAX, "outputTokenCount": 0.0, "extensionData": opaque()});
    raw["data"]["session"] = json!({"type": "foreign-session", "state": opaque()});
    raw["data"]["expirationTimeUtc"] = Value::Null;
    raw["future"] = opaque();
    let state = read(&raw);
    let mut response = state.response("c", noon()).unwrap().unwrap();
    response.messages.clear();
    assert_eq!(Value::from(state.json().clone()), raw);
    // The numbers `0` and `0.0` are two things here.
    assert_eq!(
        Value::from(state.json().clone()).to_string(),
        raw.to_string()
    );
    let again = state.response("c", noon()).unwrap().unwrap();
    assert!(again.text().contains("canonical result"));
}

#[test]
fn test_response_counter_overflow_preserves_previous_delivery() {
    let window = std::time::Duration::from_mins(1);
    let answer = |usage: Value| -> AgentResponse {
        serde_json::from_value(json!({"messages": [], "usage_details": usage})).unwrap()
    };
    let mut state = SessionState::new();
    let good = StoredResponse::new(&answer(json!({"total_token_count": 1})), None).unwrap();
    assert!(state.record("prior", &good, window, noon()).unwrap());
    let before = state.clone();
    let large = answer(json!({"total_token_count": 9_223_372_036_854_775_808_u64}));
    let result = StoredResponse::new(&large, None)
        .and_then(|large| state.record("overflow", &large, window, noon()));
    assert!(result.unwrap_err().to_string().contains("Int64"));
    assert_eq!(state, before);
}

#[test]
fn test_opaque_number_decoding_keeps_existing_float_semantics() {
    for (token, value) in [
        ("1e-9999999999999999999", 0.0),
        ("1.00000000000000001", 1.0),
        ("0e9999999999999999999", 0.0),
    ] {
        let mut raw = empty("2.0.0");
        raw["data"]["session"] = json!({"tiny": "TOKEN"});
        let text = raw.to_string().replace("\"TOKEN\"", token);
        let state = SavedState::from_text(&text).unwrap();
        assert_eq!(state.json()["data"]["session"], json!({"tiny": value}));
    }
}
