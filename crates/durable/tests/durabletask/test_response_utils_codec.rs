//! What an orchestration makes of the JSON that an agent entity gives back, and what a state keeps of an answer.

use agent_framework_durable::state::StoredResponse;
use agent_framework_durable::{SavedState, SessionState};
use serde_json::{Value, json};

use crate::state::{VERSIONS, finished, map, read, refused, small_values};
use crate::test_executors::one_call::{ask, request, response, typed};

fn says(text: &str) -> Value {
    json!({"type": "agent_response", "messages": [
        {"role": "assistant", "contents": [{"type": "text", "text": text}]},
    ]})
}

#[tokio::test]
async fn test_sparse_legacy_payloads_still_match_the_base_constructor() {
    for (raw, has_value) in [
        (json!({"type": "agent_response"}), false),
        (json!({"messages": []}), false),
        (json!({"messages": [], "value": false}), true),
        (json!({"messages": [], "value": null}), true),
        (
            json!({"messages": [], "response_id": "response", "additional_properties": {"provider": [null, false]}}),
            false,
        ),
    ] {
        let played = ask(request(true), Ok(raw.clone())).await;
        let answer = response(&played);
        assert_eq!(answer.messages.len(), 0);
        assert_eq!(answer.response_id.as_deref(), raw["response_id"].as_str());
        let properties = json!(answer.additional_properties);
        let expected = raw.get("additional_properties").cloned();
        assert_eq!(properties, expected.unwrap_or_else(|| json!({})));
        // The output of the test cannot tell "no value" and null apart, and a false value is there.
        if has_value {
            assert_eq!(played.output()["value"], raw["value"]);
        }
    }
}

#[tokio::test]
async fn test_present_response_type_requires_the_fixed_base_discriminator() {
    let types = [
        json!(null),
        json!(""),
        json!(false),
        json!(0),
        json!([]),
        json!({}),
        json!("provider.CustomResponse"),
    ];
    for kind in types {
        let mut raw = says("answer");
        raw["type"] = kind;
        let played = ask(request(true), Ok(raw)).await;
        assert!(played.failure().contains("Response type"));
    }
}

#[tokio::test]
async fn test_invalid_optional_delivery_versions_fail_without_mutation() {
    let versions = [
        json!(null),
        json!(true),
        json!(0),
        json!(2),
        json!("1"),
        json!({}),
        json!([]),
    ];
    for version in versions {
        let mut raw = says("answer");
        raw["_durable_response_version"] = version;
        let played = ask(request(true), Ok(raw)).await;
        assert!(
            played
                .failure()
                .contains("Unsupported durable response version")
        );
    }
}

#[tokio::test]
async fn test_supported_delivery_version_is_read_only_and_not_written() {
    let mut raw = says("answer");
    raw["_durable_response_version"] = json!(1);
    let played = ask(request(true), Ok(raw)).await;
    assert_eq!(response(&played).text(), "answer");
    assert_eq!(
        played.output()["response"].get("_durable_response_version"),
        None
    );
}

#[tokio::test]
async fn test_unsupported_top_level_inputs_still_fail() {
    for raw in [json!(null), json!([]), json!("response"), json!(1)] {
        let played = ask(request(true), Ok(raw)).await;
        assert!(played.failure().contains("not an answer"));
    }
}

#[tokio::test]
async fn test_retained_value_presence_precedes_conflicting_valid_message_text() {
    for value in small_values().into_iter().filter(|value| !value.is_null()) {
        let mut raw = says("42");
        raw["value"] = value.clone();
        let played = ask(typed(), Ok(raw)).await;
        assert_eq!(played.output()["value"], value);
    }
}

#[test]
fn test_explicit_null_is_not_replaced_by_conflicting_text() {
    for value in [None, Some(Value::Null)] {
        let mut raw = says("{\"count\": 7}");
        if let Some(value) = &value {
            raw["value"] = value.clone();
        }
        let stored = StoredResponse::from_core(map(raw)).unwrap();
        assert_eq!(stored.value(), value.as_ref());
        let cold = StoredResponse::from_json(stored.into_json()).unwrap();
        assert_eq!(cold.value(), value.as_ref());
    }
}

#[tokio::test]
async fn test_no_format_is_a_noop_and_matching_model_is_retained() {
    let played = ask(request(true), Ok(says("{\"count\": 7}"))).await;
    assert_eq!(played.output()["value"], json!(null));
    let mut raw = says("{\"count\": 7}");
    raw["value"] = json!({"count": 8});
    let played = ask(typed(), Ok(raw)).await;
    assert_eq!(played.output()["value"], json!({"count": 8}));
}

#[tokio::test]
async fn test_legacy_tool_errors_do_not_bypass_structured_text_validation() {
    for is_valid in [false, true] {
        let mut raw = says(if is_valid {
            "{\"count\": 7}"
        } else {
            "invalid JSON"
        });
        let failed =
            json!({"role": "tool", "contents": [{"type": "error", "message": "retryable"}]});
        raw["messages"].as_array_mut().unwrap().insert(0, failed);
        let played = ask(typed(), Ok(raw)).await;
        if is_valid {
            assert_eq!(played.output()["value"], json!({"count": 7}));
        } else {
            assert!(!played.failure().contains("invalid JSON"));
        }
    }
}

#[tokio::test]
async fn test_non_result_responses_do_not_trigger_typed_parsing() {
    for status in ["error", "already_completed", "accepted"] {
        let mut raw = says("not JSON");
        raw["additional_properties"] = json!({"durable_status": status});
        let played = ask(typed(), Ok(raw)).await;
        assert_eq!(played.output()["value"], json!(null));
        assert_eq!(response(&played).text(), "not JSON");
    }
}

#[tokio::test]
async fn test_base_projection_ignores_unknown_fields_without_mutating_raw_json() {
    let raw = json!({
        "type": "agent_response",
        "future_response": [null],
        "messages": [{
            "type": "untrusted.Message", "role": "assistant", "future_message": [false],
            "contents": [{"type": "text", "text": "answer", "future_content": [0]}],
        }],
        "value": {"type": "text", "business": [null]},
        "additional_properties": {"future": [false]},
    });
    let played = ask(request(true), Ok(raw.clone())).await;
    let answer = response(&played);
    assert_eq!(answer.text(), "answer");
    assert_eq!(
        json!(answer.additional_properties),
        raw["additional_properties"]
    );
    assert_eq!(played.output()["value"], raw["value"]);
}

#[test]
fn test_continuations_and_business_markers_never_import_or_decode_pickle() {
    let pickle = "Y2J1aWx0aW5zCmNvZGVjX3Byb2JlCih0Ui4=";
    let business = json!({"type": "untrusted.Payload", "__pickled__": pickle, "$runtimeType": "X"});
    for is_ours in [false, true] {
        let profile = if is_ours {
            json!({"profile": "agent-framework-python.continuation", "version": 1, "format": "json"})
        } else {
            json!({"profile": "foreign", "version": 1})
        };
        let raw = json!({
            "messages": [{"role": "assistant", "contents": [{"$type": "unknown", "content": business}]}],
            "value": business,
            "continuationToken": if is_ours { "e30=" } else { pickle },
            "pythonContinuationEncoding": profile,
        });
        let stored = StoredResponse::from_json(map(raw.clone())).unwrap();
        let answer = stored.response().unwrap();
        assert_eq!(answer.continuation_token.is_some(), is_ours);
        assert_eq!(stored.value(), Some(&business));
        assert_eq!(answer.messages[0].contents[0].type_name(), "unknown");
        assert_eq!(Value::Object(stored.into_json()), raw);
    }
}

#[test]
fn test_snapshot_validator_rejects_inconsistent_receipts_without_mutation() {
    let good = finished("succeeded", false, false);
    read(&good);
    for (field, value) in [
        ("correlationId", "C"),
        ("outcome", "failed"),
        ("completedAt", "2026-09-16T00:00:00.000000001Z"),
        ("resultExpiresAt", "2026-09-16T00:01:00Z"),
        ("resultState", "unavailable"),
    ] {
        let mut raw = good.clone();
        raw["data"]["completionReceipts"]["c"][field] = value.into();
        refused(&raw);
    }
}

#[test]
fn test_snapshot_timestamp_comparison_retains_exact_fraction_and_offset() {
    for fraction in ["1", "123456789", "123456789012345678901234567890123456789"] {
        let mut raw = finished("succeeded", false, false);
        raw["data"]["terminalResults"]["c"]["completedAt"] =
            format!("2026-09-16t00:00:00.{fraction}z").into();
        raw["data"]["completionReceipts"]["c"]["completedAt"] =
            format!("2026-09-16T05:30:00.{fraction}0+05:30").into();
        assert_eq!(read(&raw).into_json(), map(raw));
    }
}

#[test]
fn test_snapshot_validation_preserves_opaque_profiles_without_loading_them() {
    let mut raw = finished("succeeded", false, false);
    let response = &mut raw["data"]["terminalResults"]["c"]["response"];
    response["continuationToken"] = "bm90IEpTT04=".into();
    response["pythonContinuationEncoding"] =
        json!({"profile": "agent-framework-python.continuation", "version": 1, "format": "json"});
    response["pythonCoreFields"] =
        json!({"profile": "agent-framework-python.core-fields", "version": 1, "fields": null});
    let state: SessionState = read(&raw);
    // The answer cannot be read, and that is no reason to lose the conversation.
    state.response("c", crate::state::noon()).unwrap_err();
    assert_eq!(state.into_json(), map(raw));
}

#[test]
fn test_sparse_legacy_snapshot_is_not_upgraded_or_filled() {
    for version in &VERSIONS[..3] {
        let raw = json!({"schemaVersion": version, "data": {}});
        let state = SavedState::from_json(raw.clone()).unwrap();
        assert_eq!(state.json(), &map(raw));
    }
}

#[test]
fn test_snapshot_json_rejects_cycles_but_not_shared_subtrees() {
    // JSON has no cycles. A state that is nested without an end is the danger here.
    let deep = |depth: usize| {
        let mut raw = finished("succeeded", false, false).to_string();
        let nested = format!("{}{}", "[".repeat(depth), "]".repeat(depth));
        raw.insert_str(raw.len() - 1, &format!(",\"future\":{nested}"));
        SavedState::from_text(&raw)
    };
    deep(50).unwrap();
    deep(100_000).unwrap_err();
}
