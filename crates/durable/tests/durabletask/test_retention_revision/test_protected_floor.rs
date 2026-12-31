//! What must stay, also when the budget is over.

use super::*;

#[test]
fn test_metadata_only_floor_fails_without_any_mutation() {
    for empty in [0, 30] {
        let mut state = SessionState::new();
        for entry in 0..empty {
            push(
                &mut state,
                "request",
                Some(&format!("c{entry}")),
                old(),
                &[],
            );
        }
        let mut state = edit(&state, |raw| {
            raw["data"]["session"] = json!({"approvals": "p".repeat(20_000)});
        });
        let error = refused(&mut state, 12_000, (0.85, 0.7));
        assert_eq!((error.size, error.floor), (size(&state), size(&state)));
        assert_eq!(error.budget, 12_000);
        assert!(error.to_string().contains("floor") && error.to_string().contains("budget"));
    }
}

#[test]
fn test_floor_between_high_and_hard_limit_prevents_futile_deletion() {
    let mut state = edit(&talk(40), |raw| {
        raw["data"]["session"] = json!({"protected": "p".repeat(9_000)});
    });
    let floor = json_size(&without(&state, &all_old(&state)));
    assert!((9_600..12_000).contains(&floor), "{floor}");
    assert_eq!(refused(&mut state, 12_000, (0.8, 0.6)).floor, floor);
}

#[test]
fn test_truncation_cost_is_in_the_floor_before_any_eviction() {
    let mut state = talk(12);
    let floor = without(&state, &all_old(&state));
    let mut unmarked = floor.clone();
    unmarked["data"]
        .as_object_mut()
        .unwrap()
        .remove("truncation");
    let budget = u64::midpoint(json_size(&unmarked), json_size(&floor));
    assert!(json_size(&unmarked) < budget && budget < json_size(&floor));
    assert_eq!(
        refused(&mut state, budget, (1.0, 0.5)).floor,
        json_size(&floor)
    );
}

#[test]
fn test_unreachable_low_uses_the_reachable_floor_below_high() {
    let mut state = edit(&talk(25), |raw| {
        raw["data"]["session"] = json!({"protected": "p".repeat(9_000)});
    });
    let expected = without(&state, &all_old(&state));
    assert!((6_500..11_700).contains(&json_size(&expected)));
    assert_eq!(press(&mut state, 13_000, (0.9, 0.5)).unwrap(), 48);
    assert_eq!(json_of(&state), expected);
}

#[test]
fn test_all_recent_legacy_results_are_absolute_protections() {
    refused(&mut young(&talk(40), 80), 12_000, (0.85, 0.7));
}

#[test]
fn test_mailbox_receipts_and_control_fields_survive_transcript_eviction() {
    let mut state = talk(40);
    deliver(&mut state, "c0", 20);
    deliver(&mut state, "c1", 20);
    let mut state = edit(&young(&state, 2), |raw| {
        let data = &mut raw["data"];
        data["terminalResults"]["c0"]["futureMailboxField"] = json!({"keep": true});
        data["completionReceipts"]["c0"]["futureReceiptField"] = json!([1, 3]);
        data["session"] = json!({"service_session_id": "branch", "state": {"approvals": ["keep"]}});
        data["ingestedPositions"] = json!({"source": 99});
        data["extensionData"] =
            json!({"customIds": ["opaque-id"], "futureControl": {"keep": [1, 3]}});
    });
    let before = json_of(&state);
    assert!(budget(&mut state, 16_000).unwrap() > 0);
    assert!(!has(&state, "a0"));
    for field in [
        "terminalResults",
        "completionReceipts",
        "session",
        "ingestedPositions",
        "extensionData",
    ] {
        assert_eq!(
            state.json()["data"][field],
            before["data"][field],
            "{field}"
        );
    }
}

#[test]
fn test_only_independently_completed_recent_results_are_evictable() {
    for has_result in [false, true] {
        let mut state = talk(40);
        deliver(&mut state, "c0", 20);
        if !has_result {
            state
                .expire(now() + chrono::TimeDelta::seconds(60))
                .unwrap();
        }
        let mut state = young(&state, 4);
        let receipts = state.json()["data"]["completionReceipts"].clone();
        assert!(budget(&mut state, 12_000).unwrap() > 0);
        assert!(!has(&state, "a0"));
        assert!(has(&state, "u1") && has(&state, "a1"));
        assert_eq!(state.json()["data"]["completionReceipts"], receipts);
    }
}

#[test]
fn test_undated_response_requires_independent_completion_before_eviction() {
    for has_receipt in [false, true] {
        let mut state = talk(40);
        if has_receipt {
            deliver(&mut state, "c0", 20);
        }
        let mut state = edit(&state, |raw| {
            for entry in &mut raw["data"]["conversationHistory"].as_array_mut().unwrap()[..2] {
                entry.as_object_mut().unwrap().remove("createdAt");
            }
        });
        let before = json_of(&state);
        assert!(budget(&mut state, 12_000).unwrap() > 0);
        let left: Vec<_> = state
            .entries()
            .filter(|entry| entry.correlation_id() == Some("c0"))
            .map(|entry| Value::Object(entry.json().clone()))
            .collect();
        let all = &before["data"]["conversationHistory"].as_array().unwrap()[..2];
        assert_eq!(left, if has_receipt { &[] } else { all });
        for field in ["terminalResults", "completionReceipts"] {
            assert_eq!(state.json()["data"][field], before["data"][field]);
        }
    }
}

#[test]
fn test_delivery_records_alone_can_fill_the_floor() {
    for is_result in [false, true] {
        let mut state = talk(40);
        deliver(&mut state, "c0", if is_result { 30_000 } else { 1 });
        let mut state = edit(&state, |raw| {
            if !is_result {
                let receipt = &mut raw["data"]["completionReceipts"]["c0"];
                receipt["futureReceiptField"] = "p".repeat(30_000).into();
            }
        });
        assert!(refused(&mut state, 12_000, (0.85, 0.7)).floor > 30_000);
    }
}

#[test]
fn test_entry_schema_and_usage_metadata_are_not_transcript_capacity() {
    let mut state = edit(&talk(40), |raw| {
        let entries = &mut raw["data"]["conversationHistory"];
        entries[0]["responseSchema"] = json!({"largeControl": "s".repeat(2_000)});
        entries[0]["orchestrationId"] = "workflow".into();
        entries[1]["usage"] = json!({"inputTokenCount": 10, "extensionData": {"opaque": "keep"}});
    });
    let mut before = json_of(&state)["data"]["conversationHistory"]
        .as_array()
        .unwrap()[..2]
        .to_vec();
    assert!(budget(&mut state, 10_000).unwrap() > 0);
    for entry in &mut before {
        entry["messages"] = json!([]);
    }
    let entries = state.json()["data"]["conversationHistory"]
        .as_array()
        .unwrap();
    assert_eq!(entries[..2], before);
}
