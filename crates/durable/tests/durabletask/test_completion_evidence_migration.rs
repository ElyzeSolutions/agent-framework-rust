//! Port of `test_completion_evidence_migration.py`: only the old deployment can say how an old turn ended.

mod envelope;

use agent_framework_core::types::Message;
use agent_framework_durable::StateCapacityError;
use agent_framework_durable::state::{OldTurns, message_identity};
use chrono::TimeDelta;
use serde_json::{Value, json};

use crate::migration::{
    COMPLETED_AT, END, OLD, OLD_VERSIONS, SESSION, answer, apply, data, digest, entry, failed,
    inputs, known, message, migration, now, place, refused, result, source, turns, with_end,
    with_history, with_turns,
};
use crate::moved::{Program, proven_order};
use crate::state::map;

fn good() -> Value {
    result("done", "succeeded")
}

fn empty() -> Value {
    with_history(json!([]))
}

/// The proof with one other field must not be taken.
fn refuse_field(field: &str, value: &Value) {
    let mut result = good();
    result[field] = value.clone();
    refused(&empty(), &with_turns(&empty(), &[result]));
}

#[test]
fn test_original_completion_time_and_shared_result_survive_new_grace() {
    for version in OLD_VERSIONS {
        for (outcome, kind) in [("succeeded", "response"), ("failed", "errorResponse")] {
            let mut source = with_history(json!([answer(kind, json!([]))]));
            source["schemaVersion"] = version.into();
            let original = result("done", outcome);
            let order = with_turns(&source, std::slice::from_ref(&original));
            let mut state = apply(&source, &order).unwrap();
            let data = json!(state.json())["data"].clone();
            assert_eq!(data["terminalResults"], json!({"done": with_end(original)}));
            let receipt = json!({
                "correlationId": "done", "outcome": outcome, "completedAt": COMPLETED_AT,
                "resultExpiresAt": END, "resultState": "available",
            });
            assert_eq!(data["completionReceipts"], json!({"done": receipt}));
            assert_eq!(
                data["conversationHistory"],
                source["data"]["conversationHistory"]
            );
            assert_eq!(data["migration"]["sourceDigest"], digest(&source));
            assert_eq!(
                data["migration"]["completionEvidenceId"],
                "completion-journal-1"
            );
            assert_eq!(state.expire(now() + TimeDelta::minutes(1)).unwrap(), 1);
            let data = &json!(state.json())["data"];
            assert_eq!(data["terminalResults"], json!({}));
            let receipt = &data["completionReceipts"]["done"];
            assert_eq!(receipt["completedAt"], COMPLETED_AT);
            assert_eq!(receipt["outcome"], outcome);
            assert_eq!(receipt["resultState"], "unavailable");
        }
    }
}

#[test]
fn test_every_nonempty_history_kind_requires_completion_evidence() {
    for kind in ["request", "response", "errorResponse", "compaction"] {
        let mut entry = answer(kind, json!([]));
        if kind == "compaction" {
            entry.as_object_mut().unwrap().remove("correlationId");
        }
        entry["messages"][0]
            .as_object_mut()
            .unwrap()
            .remove("messageId");
        let source = with_history(json!([entry]));
        let list = inputs(&source, &[], None);
        refused(&source, &migration().with_inputs(list));
    }
}

#[test]
fn test_used_source_without_history_still_requires_completion_journal() {
    let mut cut = empty();
    cut["data"]["truncation"] =
        json!({"evictedMessageCount": 2, "firstEvictedAt": OLD, "lastEvictedAt": OLD});
    refused(&cut, &migration());
    let mut counted = empty();
    counted["data"]["ingestedPositions"] = json!({"upstream": 0});
    let places = json!([place("upstream", 0)]);
    let list = inputs(
        &counted,
        &[message(0, "upstream", "accepted")],
        Some(places),
    );
    refused(&counted, &migration().with_inputs(list));
}

#[test]
fn test_truly_fresh_legacy_source_needs_no_completion_journal() {
    for source in [empty(), json!({"schemaVersion": "1.1.0", "data": {}})] {
        let data = data(&source, &migration());
        assert_eq!(data["terminalResults"], json!({}));
        assert_eq!(data["completionReceipts"], json!({}));
        assert_eq!(data["migration"].get("completionEvidenceId"), None);
        assert_eq!(data["conversationHistory"], json!([]));
    }
}

#[test]
fn test_empty_complete_journal_can_assert_used_request_only_source_had_no_completions() {
    let source = with_history(json!([answer("request", json!([]))]));
    let data = data(&source, &with_turns(&source, &[]));
    assert_eq!(data["completionReceipts"], json!({}));
    assert_eq!(
        data["migration"]["completionEvidenceId"],
        "completion-journal-1"
    );
    assert_eq!(
        data["conversationHistory"],
        source["data"]["conversationHistory"]
    );
}

#[test]
fn test_explicit_cutover_preserves_history_without_inventing_historical_completions() {
    let source = with_history(json!([
        entry("request", "done", "a"),
        entry("response", "done", "b"),
        entry("errorResponse", "failed-old", "c"),
    ]));
    refused(&source, &migration());
    let data = data(&source, &migration().with_turns(OldTurns::Cutover));
    assert_eq!(
        data["conversationHistory"],
        source["data"]["conversationHistory"]
    );
    assert_eq!(data["terminalResults"], json!({}));
    assert_eq!(data["completionReceipts"], json!({}));
}

#[test]
fn test_empty_journal_cannot_discard_a_retained_completion() {
    for kind in ["response", "errorResponse"] {
        let source = with_history(json!([answer(kind, json!([]))]));
        refused(&source, &with_turns(&source, &[]));
    }
}

#[test]
fn test_complete_journal_carries_pruned_originals_independently_of_retained_history() {
    for (is_compacted, is_cut) in [(false, true), (true, false), (true, true)] {
        let mut source = with_history(json!([entry("response", "done", "b")]));
        if is_compacted {
            let history = source["data"]["conversationHistory"].as_array_mut();
            history.unwrap().push(entry("compaction", "", "c"));
        }
        if is_cut {
            source["data"]["truncation"] =
                json!({"evictedMessageCount": 4, "firstEvictedAt": OLD, "lastEvictedAt": OLD});
        }
        let originals = [
            good(),
            result("pruned-success", "succeeded"),
            failed("pruned-failure"),
        ];
        let data = data(&source, &with_turns(&source, &originals));
        assert_eq!(data["completionReceipts"].as_object().unwrap().len(), 3);
        for original in originals {
            let id = original["correlationId"].as_str().unwrap().to_owned();
            assert_eq!(data["terminalResults"][id], with_end(original));
        }
        for (name, value) in source["data"].as_object().unwrap() {
            assert_eq!(data[name], *value);
        }
    }
}

#[test]
fn test_unknown_json_and_optional_presence_survive_at_original_locations() {
    for has_time in [false, true] {
        let mut source = with_history(json!([entry("errorResponse", "done", "b")]));
        source["futureRoot"] = json!({"opaque": [false, 0, null, "雪😀"]});
        source["data"]["expirationTimeUtc"] = json!(null);
        source["data"]["session"] =
            json!({"session_id": SESSION, "state": {"provider": {"original": [1]}}});
        let mut original = failed("done");
        original["futureResult"] = json!({"opaque": [false, 0, null]});
        original["error"]["details"] = json!(null);
        original["error"]["futureError"] = json!([false, null]);
        original["response"] = json!({
            "value": null,
            "futureResponse": {"opaque": [false, 0, null]},
            "extensionData": {},
            "usage": {"inputTokenCount": 0, "extensionData": {}, "futureUsage": null},
            "continuationToken": "AAEC",
            "foreignContinuationProfile": {"opaque": [1]},
            "messages": [
                {"role": "assistant", "futureMessage": null},
                {"role": "assistant", "contents": [], "extensionData": {}, "authorName": "", "messageId": ""},
                {"role": "assistant", "contents": [
                    {"$type": "unknown", "content": null, "futureContent": [false, 0]},
                    {"$type": "functionResult", "callId": "call", "result": null, "extensionData": null},
                    {"$type": "functionResult", "callId": "absent-result"},
                ]},
            ],
        });
        if has_time {
            original["response"]["createdAt"] = OLD.into();
        }
        let order = with_turns(&source, std::slice::from_ref(&original));
        let new = json!(apply(&source, &order).unwrap().json());
        assert_eq!(new["data"]["terminalResults"]["done"], with_end(original));
        assert_eq!(new["futureRoot"], source["futureRoot"]);
        for (name, value) in source["data"].as_object().unwrap() {
            assert_eq!(new["data"][name], *value);
        }
    }
}

#[test]
fn test_every_duplicate_transcript_correlation_checks_affirmative_failure() {
    let error = json!([{"$type": "error", "message": "failed", "errorCode": "provider"}]);
    for bad in [
        answer("errorResponse", json!([])),
        answer("response", error),
    ] {
        let plain = answer("response", json!([]));
        for history in [json!([plain, bad]), json!([bad, plain])] {
            let source = with_history(history);
            refused(&source, &with_turns(&source, &[good()]));
            let data = data(&source, &with_turns(&source, &[failed("done")]));
            assert_eq!(data["terminalResults"]["done"]["outcome"], "failed");
        }
    }
}

#[test]
fn test_only_non_tool_invocation_error_contradicts_journal_success() {
    for role in ["user", "assistant", "system", "tool"] {
        for code in ["provider_error", "response_expired"] {
            let mut entry = answer("response", json!([{"$type": "error", "errorCode": code}]));
            entry["messages"][0]["role"] = role.into();
            let source = with_history(json!([entry]));
            let end = apply(&source, &with_turns(&source, &[good()]));
            let is_wrong = role != "tool" && code != "response_expired";
            assert_eq!(end.is_err(), is_wrong, "{role} {code}");
        }
    }
}

#[test]
fn test_availability_acknowledgements_are_not_original_results_even_with_known_outcome() {
    for outcome in ["succeeded", "failed"] {
        for status in ["accepted", "already_completed", "expired-error"] {
            let mut original = result("done", outcome);
            original["response"]["extensionData"] = json!({"durable_outcome": outcome});
            if status == "expired-error" {
                let error = json!({"$type": "error", "errorCode": "response_expired", "message": "Expired."});
                original["response"]["messages"] = json!([{"role": "system", "contents": [error]}]);
            } else {
                original["response"]["extensionData"]["durable_status"] = status.into();
            }
            let error = refused(&empty(), &with_turns(&empty(), &[original]));
            assert!(error.contains("availability acknowledgements"), "{error}");
        }
    }
}

#[test]
fn test_snapshot_digest_binds_raw_missing_fields_and_unknown_json_before_defaults() {
    let source = json!({"schemaVersion": "1.1.0", "data": {}, "future": ["雪", false, 0, null]});
    let order = with_turns(&source, &[good()]);
    let data = data(&source, &order);
    assert_eq!(data["migration"]["sourceDigest"], digest(&source));
    let mut filled = source.clone();
    filled["data"]["conversationHistory"] = json!([]);
    let mut changed = source.clone();
    changed["future"][1] = json!(0);
    for other in [filled, changed] {
        assert!(refused(&other, &order).contains("sourceDigest does not match"));
    }
    let error = order
        .apply(&map(source), &"0".repeat(64), now())
        .unwrap_err();
    assert!(error.message().contains("source_digest does not match"));
}

#[test]
fn test_unsupported_legacy_entries_cannot_become_writable_v2_even_with_complete_journal() {
    for entry in [
        json!({"messages": []}),
        json!({"$type": "future", "messages": []}),
        json!({"jsonType": "response"}),
    ] {
        let source = with_history(json!([entry]));
        refused(&source, &with_turns(&source, &[good()]));
    }
}

#[test]
fn test_delivery_journal_stays_separate_and_unversioned_receipts_stay_opaque() {
    let name = |message: &Message| message_identity(message).unwrap();
    let mut pending = answer("request", json!([]));
    pending["messages"][0]
        .as_object_mut()
        .unwrap()
        .remove("messageId");
    let mut source = with_history(json!([pending]));
    source["data"]["ingestedPositions"] = json!({"upstream": 3});
    source["data"]["ingestedMessages"] = json!({"not-runtime-receipts": ["opaque", null, false]});
    let first = message(1, "upstream", "first");
    let third = message(3, "upstream", "third");
    let revised = message(3, "upstream", "third revised");
    let places = json!([
        place("upstream", 3),
        place("upstream", 1),
        place("upstream", 3)
    ]);
    let all = [revised.clone(), first.clone(), third.clone()];
    let list = inputs(&source, &all, Some(places));
    let order = with_turns(&source, &[]);
    let data = data(&source, &order.clone().with_inputs(list.clone()));
    let expected = json!({
        "wf_upstream_1": [name(&first)], "wf_upstream_3": [name(&revised), name(&third)],
    });
    assert_eq!(known(&data), expected);
    assert_eq!(data["ingestedMessages"], source["data"]["ingestedMessages"]);
    assert_eq!(data["migration"]["evidenceId"], "operator-journal-1");
    assert_eq!(
        data["migration"]["completionEvidenceId"],
        "completion-journal-1"
    );
    // The proof about the turns says nothing about the messages.
    refused(&source, &order);
    let mut twice = list;
    for field in ["messages", "messagePositions"] {
        let first = twice[field][0].clone();
        twice[field].as_array_mut().unwrap().push(first);
    }
    refused(&source, &order.with_inputs(twice));
}

#[test]
fn test_unversioned_ingested_messages_are_not_completion_or_delivery_evidence() {
    for opaque in [
        json!(null),
        json!([]),
        json!(false),
        json!({"legacy": ["no digest"]}),
    ] {
        let mut pending = answer("request", json!([]));
        pending["messages"][0]
            .as_object_mut()
            .unwrap()
            .remove("messageId");
        let mut source = with_history(json!([pending]));
        source["data"]["ingestedMessages"] = opaque.clone();
        let data = data(&source, &with_turns(&source, &[]));
        assert_eq!(data.get("pythonIngestion"), None);
        assert_eq!(data["ingestedMessages"], opaque);
        refused(&source, &migration());
    }
}

#[test]
fn test_oversize_rejection_protects_whole_source_and_evidence() {
    let mut source = with_history(json!([entry("response", "done", "b")]));
    source["future"] = "雪😀".repeat(20).into();
    let order = with_turns(&source, &[good()]);
    let state = apply(&source, &order).unwrap();
    let size = json!(state.json()).to_string().len() as u64;
    assert_eq!(
        apply(&source, &order.clone().with_max_bytes(size)).unwrap(),
        state
    );
    let error = apply(&source, &order.with_max_bytes(size - 1)).unwrap_err();
    let error = StateCapacityError::of(&error).unwrap();
    assert_eq!(
        (error.size, error.floor, error.budget),
        (size, size, size - 1)
    );
}

#[tokio::test]
async fn test_deprecated_known_outcomes_flag_still_requires_boolean() {
    for value in [json!(null), json!(0), json!(1), json!("false")] {
        let mut order = proven_order(&source(), &[failed("done")]);
        order["requireKnownOutcomes"] = value;
        let text = "require_known_outcomes must be a boolean";
        Program::new(None)
            .refuse("migrate", Some(order), text)
            .await;
    }
}
