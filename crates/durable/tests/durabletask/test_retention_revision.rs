//! Which messages go when a state is too large, and which ones never do.

use agent_framework_core::types::{AgentResponse, Message};
use agent_framework_durable::retention::{HIGH_WATERMARK, LOW_WATERMARK, SCHEDULER_STATE_LIMIT};
use agent_framework_durable::state::StoredResponse;
use agent_framework_durable::{Retention, RetentionMode, SessionState, StateBudget};
use serde_json::{Value, json};

use crate::retention::{
    budget, edit, ids, json_size, now, old, press, push, refused, size, smallest, talk, text,
    turns, without,
};

fn json_of(state: &SessionState) -> Value {
    Value::Object(state.json().clone())
}

fn deliver(state: &mut SessionState, turn: &str, chars: usize) {
    let answer = AgentResponse {
        messages: vec![Message::assistant("r".repeat(chars))],
        ..AgentResponse::default()
    };
    let answer = StoredResponse::new(&answer, None).unwrap();
    let window = std::time::Duration::from_secs(60);
    assert!(state.record(turn, &answer, window, now()).unwrap());
}

/// All but the newest turn.
fn all_old(state: &SessionState) -> Vec<String> {
    let mut ids = ids(state);
    ids.truncate(ids.len() - 2);
    ids
}

fn has(state: &SessionState, id: &str) -> bool {
    ids(state).iter().any(|known| known == id)
}

/// The entries whose number fits are from this moment.
fn young(state: &SessionState, count: usize) -> SessionState {
    edit(state, |raw| {
        let entries = raw["data"]["conversationHistory"].as_array_mut().unwrap();
        for entry in entries.iter_mut().take(count) {
            entry["createdAt"] = now().to_rfc3339().into();
        }
    })
}

mod test_configuration {
    use super::*;

    #[test]
    fn test_public_aliases_and_non_deleting_defaults() {
        assert_eq!(SCHEDULER_STATE_LIMIT, 1_048_576);
        assert_eq!((HIGH_WATERMARK, LOW_WATERMARK), (0.85, 0.70));
        assert_eq!(Retention::default().max_bytes(SCHEDULER_STATE_LIMIT), None);
    }

    #[test]
    fn test_pruning_and_pressure_are_independent() {
        let budgets = [
            (StateBudget::Off, None),
            (StateBudget::Bytes(1), Some(1)),
            (StateBudget::Bytes(24_000), Some(24_000)),
            (StateBudget::BackendLimit, Some(SCHEDULER_STATE_LIMIT)),
        ];
        for mode in [RetentionMode::KeepAll, RetentionMode::FollowCompaction] {
            for (budget, bytes) in budgets {
                let rules = Retention::new().with_mode(mode).with_budget(budget);
                rules.check().unwrap();
                assert_eq!(rules.mode, mode);
                assert_eq!(rules.max_bytes(SCHEDULER_STATE_LIMIT), bytes);
            }
        }
    }

    #[test]
    fn test_invalid_budgets_raise_value_error() {
        let rules = Retention::new().with_budget(StateBudget::Bytes(0));
        assert!(
            rules
                .check()
                .unwrap_err()
                .to_string()
                .contains("max_state_bytes")
        );
    }

    #[test]
    fn test_invalid_watermark_types_and_ranges() {
        for value in [0.0, -0.1, 1.1, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            for (high, low) in [(value, 0.70), (0.85, value)] {
                let error = Retention::new()
                    .with_watermarks(high, low)
                    .check()
                    .unwrap_err();
                assert!(error.to_string().contains("watermark"), "{high} {low}");
            }
        }
    }

    #[test]
    fn test_watermarks_must_be_strictly_ordered() {
        for (high, low) in [(0.7, 0.7), (0.6, 0.7), (1.0, 1.0)] {
            let error = Retention::new()
                .with_watermarks(high, low)
                .check()
                .unwrap_err();
            assert!(error.to_string().contains("watermark"));
        }
    }

    #[test]
    fn test_high_watermark_may_equal_one() {
        Retention::new().with_watermarks(1.0, 0.5).check().unwrap();
    }

    #[test]
    fn test_enforcement_validates_watermarks_even_below_pressure() {
        let error = press(&mut talk(1), 1_000_000, (f64::NAN, 0.7)).unwrap_err();
        assert!(error.to_string().contains("watermark"));
    }
}

mod test_protected_floor {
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
            data["session"] =
                json!({"service_session_id": "branch", "state": {"approvals": ["keep"]}});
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
            entries[1]["usage"] =
                json!({"inputTokenCount": 10, "extensionData": {"opaque": "keep"}});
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
}

mod test_selection_and_measurements {
    use super::*;

    fn long(id: &str) -> Value {
        text(id, "user", &"x".repeat(400))
    }

    #[test]
    fn test_each_known_transcript_kind_is_storage_eligible() {
        for kind in ["request", "response", "errorResponse", "compaction"] {
            let mut state = SessionState::new();
            for number in 0..30 {
                let id = format!("old-{number}");
                let turn = (kind != "compaction").then_some(id.as_str());
                push(&mut state, kind, turn, old(), &[long(&id)]);
            }
            turns(&mut state, 1, 400, |_| old());
            assert!(budget(&mut state, 8_000).unwrap() > 0, "{kind}");
            assert!(!has(&state, "old-0"));
            assert!(ids(&state).ends_with(&["u0".to_owned(), "a0".to_owned()]));
        }
    }

    #[test]
    fn test_expired_runtime_error_content_is_evictable() {
        let mut state = SessionState::new();
        for number in 0..35 {
            let error = json!({
                "role": "assistant", "messageId": format!("error-{number}"),
                "contents": [{"$type": "error", "message": "e".repeat(500)}],
            });
            push(
                &mut state,
                "errorResponse",
                Some(&format!("failed-{number}")),
                old(),
                &[error],
            );
        }
        assert!(budget(&mut state, 10_000).unwrap() > 0);
        assert!(!has(&state, "error-0") && has(&state, "error-34"));
        assert!(size(&state) <= 7_000);
    }

    #[test]
    fn test_error_delivery_protection_applies_only_inside_legacy_window() {
        for seconds in [30, 60] {
            let mut state = SessionState::new();
            let time = now() - chrono::TimeDelta::seconds(seconds);
            push(
                &mut state,
                "errorResponse",
                Some("failed"),
                time,
                &[long("failure")],
            );
            turns(&mut state, 40, 400, |_| old());
            assert!(budget(&mut state, 12_000).unwrap() > 0);
            assert_eq!(has(&state, "failure"), seconds == 30);
        }
    }

    #[test]
    fn test_custom_high_watermark_controls_trigger_and_low_controls_target() {
        let mut state = talk(16);
        let before = state.clone();
        let budget = size(&state) * 2;
        assert_eq!(press(&mut state, budget, (0.75, 0.7)).unwrap(), 0);
        assert_eq!(state, before);
        let (count, expected) = smallest(&state, budget / 4, 1);
        assert_eq!(press(&mut state, budget, (0.4, 0.25)).unwrap(), count);
        assert_eq!(json_of(&state), expected);
    }

    #[test]
    fn test_low_target_includes_truncation_and_does_not_over_evict() {
        for before in [0, 9, 99, 999] {
            let mut state = edit(&talk(40), |raw| {
                if before > 0 {
                    let time = old().to_rfc3339();
                    raw["data"]["truncation"] = json!({
                        "evictedMessageCount": before, "firstEvictedAt": time, "lastEvictedAt": time,
                        "futureEvidence": {"keep": [1, 3]},
                    });
                }
            });
            let (count, expected) = smallest(&state, 18_000, 1);
            assert_eq!(press(&mut state, 20_000, (0.95, 0.9)).unwrap(), count);
            assert_eq!(json_of(&state), expected);
            assert_eq!(press(&mut state, 20_000, (0.95, 0.9)).unwrap(), 0);
        }
    }

    #[test]
    fn test_mixed_unicode_and_large_tool_payloads_choose_the_smallest_atomic_prefix() {
        let mut state = SessionState::new();
        for number in 0..30 {
            let body = if number % 2 == 1 {
                "界🚀".repeat(200)
            } else {
                "plain".repeat(100)
            };
            let id = format!("call-{number}");
            let call = json!({"$type": "functionCall", "callId": id, "name": "lookup", "arguments": {"q": body}});
            let result =
                json!({"$type": "functionResult", "callId": id, "result": {"records": [body]}});
            let messages = vec![
                json!({"role": "assistant", "messageId": id, "contents": [call]}),
                json!({"role": "tool", "messageId": format!("result-{number}"), "contents": [result]}),
            ];
            push(
                &mut state,
                "response",
                Some(&format!("tools-{number}")),
                old(),
                &messages,
            );
        }
        turns(&mut state, 1, 400, |_| old());
        let (count, expected) = smallest(&state, 28_000, 2);
        assert!(count < 60);
        assert_eq!(press(&mut state, 40_000, (0.85, 0.7)).unwrap(), count);
        assert_eq!(json_of(&state), expected);
    }

    #[test]
    fn test_summaries_do_not_replace_the_newest_exchange() {
        let mut state = talk(40);
        push(&mut state, "compaction", None, now(), &[long("summary")]);
        assert!(budget(&mut state, 12_000).unwrap() > 0);
        assert!(has(&state, "u39") && has(&state, "a39"));
    }

    #[test]
    fn test_unknown_entries_and_already_empty_envelopes_remain_opaque() {
        let mut state = SessionState::new();
        let opaque = json!({"role": "assistant", "messageId": "opaque", "contents": [{"$type": "unknown", "content": {}}]});
        push(&mut state, "request", Some("empty"), old(), &[]);
        turns(&mut state, 40, 400, |_| old());
        let mut state = edit(&state, |raw| {
            raw["data"]["conversationHistory"][0]["responseSchema"] = json!({"keep": true});
            raw["data"]["conversationHistory"][79]["messages"][0] = opaque.clone();
        });
        let before = state.json()["data"]["conversationHistory"][0].clone();
        assert!(budget(&mut state, 12_000).unwrap() > 0);
        assert_eq!(state.json()["data"]["conversationHistory"][0], before);
        assert!(!has(&state, "u0"));
    }
}

mod test_atomicity_and_isolation {
    use super::*;
    use crate::retention::{call, respond, result};

    #[test]
    fn test_reasoning_call_and_result_are_one_oldest_group() {
        for has_gap in [false, true] {
            let mut thought: Message = serde_json::from_value(json!({
                "type": "message", "role": "assistant",
                "contents": [{"type": "text_reasoning", "text": "reason".repeat(100)}],
            }))
            .unwrap();
            thought.message_id = Some("reason".to_owned());
            let mut messages = vec![
                thought,
                call(false, "call", "t", 0),
                result(false, "result", "t"),
            ];
            if has_gap {
                let mut gap = Message::user("gap");
                gap.message_id = Some("gap".to_owned());
                messages.insert(2, gap);
            }
            let mut state = SessionState::new();
            respond(&mut state, "tools", messages);
            turns(&mut state, 20, 400, |_| old());
            let budget = size(&state) - 1;
            assert_eq!(press(&mut state, budget, (1.0, 0.99)).unwrap(), 3);
            assert!(!has(&state, "reason") && !has(&state, "call") && !has(&state, "result"));
            assert_eq!(has(&state, "gap"), has_gap);
        }
    }

    #[test]
    fn test_system_intersection_protects_the_entire_persisted_group() {
        let group = |id: &str, role: &str| {
            let mut message = text(id, role, &"x".repeat(400));
            message["extensionData"] = json!({"_group": {"id": "atomic-policy"}});
            message
        };
        let mut state = SessionState::new();
        let messages = vec![group("policy", "system"), group("linked", "assistant")];
        push(&mut state, "request", Some("policy"), old(), &messages);
        turns(&mut state, 40, 400, |_| old());
        let before = state.json()["data"]["conversationHistory"][0].clone();
        assert!(budget(&mut state, 12_000).unwrap() > 0);
        assert_eq!(state.json()["data"]["conversationHistory"][0], before);
    }

    #[test]
    fn test_current_exchange_protects_its_non_contiguous_tool_declaration() {
        let mut state = SessionState::new();
        respond(&mut state, "earlier", [call(false, "call", "t", 0)]);
        turns(&mut state, 40, 400, |_| old());
        respond(&mut state, "c39", [result(false, "result", "t")]);
        assert!(budget(&mut state, 12_000).unwrap() > 0);
        for id in ["call", "result", "u39", "a39"] {
            assert!(has(&state, id), "{id}");
        }
    }

    #[test]
    fn test_nested_annotations_and_payloads_never_alias_planning_copies() {
        let mut state = edit(&talk(40), |raw| {
            let entries = raw["data"]["conversationHistory"].as_array_mut().unwrap();
            for (number, entry) in entries.iter_mut().enumerate() {
                entry["messages"][0]["extensionData"] = json!({
                    "_excluded": true,
                    "_group": {"id": format!("saved-{number}"), "token_count": 999_999, "future": {"values": [1, 2]}},
                    "future": {"values": [1, 3]},
                });
            }
        });
        let before = json_of(&state)["data"]["conversationHistory"]
            .as_array()
            .unwrap()
            .clone();
        assert!(budget(&mut state, 24_000).unwrap() > 0);
        let left = state.json()["data"]["conversationHistory"]
            .as_array()
            .unwrap();
        assert!(left.len() > 2);
        assert!(before.ends_with(left));
    }

    #[test]
    fn test_missing_or_duplicate_message_ids_do_not_alias_eviction_origins() {
        for id in [None, Some("duplicate")] {
            let mut state = edit(&talk(40), |raw| {
                for entry in raw["data"]["conversationHistory"].as_array_mut().unwrap() {
                    let message = entry["messages"][0].as_object_mut().unwrap();
                    message.remove("messageId");
                    message.extend(id.map(|id| ("messageId".to_owned(), Value::from(id))));
                }
            });
            let removed = budget(&mut state, 12_000).unwrap();
            assert!((1..78).contains(&removed));
            assert_eq!(ids(&state).len(), 80 - removed);
        }
    }
}
