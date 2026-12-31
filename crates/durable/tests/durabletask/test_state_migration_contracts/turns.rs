//! The proof about the finished turns.

use agent_framework_core::types::AgentResponse;
use agent_framework_durable::state::OldTurns;
use serde_json::json;

use crate::migration::{
    COMPLETED_AT, END, OLD, OLD_VERSIONS, apply, custom, data, digest, entry, failed, inputs,
    migration, now, proven, refused, result, source, turns, with_end,
};
use crate::state::{at, finished, read};

const NEEDS_PROOF: &str = "authoritative completion evidence";

#[test]
fn test_every_used_history_kind_needs_an_explicit_completion_journal() {
    for kind in ["request", "response", "errorResponse", "compaction"] {
        let mut source = source();
        source["data"]["conversationHistory"] = json!([entry(kind, "done", "custom-id")]);
        assert!(refused(&source, &migration()).contains(NEEDS_PROOF));
        let results = match kind {
            "response" => vec![result("done", "succeeded")],
            "errorResponse" => vec![failed("done")],
            _ => Vec::new(),
        };
        let proof = OldTurns::Proven(turns(&source, &results));
        let data = data(&source, &migration().with_turns(proof));
        assert_eq!(
            data["conversationHistory"],
            source["data"]["conversationHistory"]
        );
        let count = |name: &str| data[name].as_object().unwrap().len();
        assert_eq!(count("completionReceipts"), results.len());
        assert_eq!(count("terminalResults"), results.len());
        for result in results {
            let receipt = &data["completionReceipts"]["done"];
            assert_eq!(receipt["outcome"], result["outcome"]);
            assert_eq!(receipt["resultState"], "available");
            assert_eq!(receipt["completedAt"], COMPLETED_AT);
            assert_eq!(receipt["resultExpiresAt"], END);
            assert_eq!(data["terminalResults"]["done"], with_end(result));
        }
    }
}

#[test]
fn test_partial_and_contentless_recorded_responses_cannot_establish_success() {
    for contents in [
        json!([]),
        json!([{"$type": "text", "text": "apparently successful partial answer"}]),
    ] {
        let mut source = source();
        let answer = &mut source["data"]["conversationHistory"][1];
        answer["$type"] = "response".into();
        answer["messages"][0]["contents"] = contents;
        assert!(refused(&source, &migration()).contains(NEEDS_PROOF));
        let original = result("done", "succeeded");
        let proof = OldTurns::Proven(turns(&source, std::slice::from_ref(&original)));
        let data = data(&source, &migration().with_turns(proof));
        assert_eq!(data["terminalResults"]["done"], with_end(original));
        assert_eq!(
            data["completionReceipts"]["done"]["completedAt"],
            COMPLETED_AT
        );
        assert_eq!(
            data["conversationHistory"],
            source["data"]["conversationHistory"]
        );
    }
}

#[test]
fn test_failure_usage_contentless_failure_and_unfinished_requests_remain_distinct() {
    let usage = json!({"inputTokenCount": 3, "futureUsage": {"keep": [1]}});
    let mut source = source();
    let history = source["data"]["conversationHistory"]
        .as_array_mut()
        .unwrap();
    history[1]["usage"] = usage.clone();
    let mut empty = entry("errorResponse", "empty", "custom-id");
    empty["messages"] = json!([]);
    history.push(empty);
    let mut accepted = entry("request", "accepted-without-response", "custom-id");
    accepted["messages"][0]["contents"] = json!([]);
    history.push(accepted);
    history.push(entry("request", "unfinished", "custom-id"));
    let (mut original, mut empty) = (failed("done"), failed("empty"));
    original["response"]["usage"] = usage;
    empty["response"]["messages"] = json!([]);
    let proof = OldTurns::Proven(turns(&source, &[original, empty]));
    let state = apply(&source, &migration().with_turns(proof)).unwrap();
    let data = &json!(state.json())["data"];
    assert_eq!(data["terminalResults"].as_object().unwrap().len(), 2);
    assert_eq!(
        data["terminalResults"]["empty"]["response"]["messages"],
        json!([])
    );
    let answer: AgentResponse = state.response("done", now()).unwrap().unwrap();
    assert_eq!(json!(answer.usage_details), json!({"input_token_count": 3}));
    for receipt in data["completionReceipts"].as_object().unwrap().values() {
        assert_eq!(receipt["outcome"], "failed");
    }
    for id in ["accepted-without-response", "unfinished"] {
        assert_eq!(state.response(id, now()).unwrap(), None);
    }
    assert_eq!(
        data["conversationHistory"],
        source["data"]["conversationHistory"]
    );
}

#[test]
fn test_history_loss_requires_completion_journal_independently_of_complete_input_journal() {
    for loss in ["truncation", "compaction"] {
        for has_inputs in [false, true] {
            let mut source = source();
            if loss == "truncation" {
                source["data"]["truncation"] = json!({
                    "evictedMessageCount": 20, "firstEvictedAt": OLD, "lastEvictedAt": OLD, "future": [1],
                });
            } else {
                let history = source["data"]["conversationHistory"].as_array_mut();
                history.unwrap().push(entry("compaction", "", "custom-id"));
            }
            let mut order = migration();
            if has_inputs {
                let list = inputs(&source, &[custom("complete accepted input")], None);
                order = order.with_inputs(list);
            }
            assert!(refused(&source, &order).contains(NEEDS_PROOF));
            let originals = [failed("done"), result("pruned", "succeeded")];
            let proof = OldTurns::Proven(turns(&source, &originals));
            let data = data(&source, &order.with_turns(proof));
            let [done, pruned] = originals.map(with_end);
            assert_eq!(
                data["terminalResults"],
                json!({"done": done, "pruned": pruned})
            );
            assert_eq!(
                data["conversationHistory"],
                source["data"]["conversationHistory"]
            );
            assert_eq!(data.get("truncation"), source["data"].get("truncation"));
        }
    }
}

#[test]
fn test_metadata_exact_contract_fixed_now_repeatability_and_parent_owned_idempotency() {
    let source = source();
    let order = proven(&source);
    let first = apply(&source, &order).unwrap();
    assert_eq!(first, apply(&source, &order).unwrap());
    assert_eq!(
        json!(first.json())["data"]["migration"],
        json!({
            "id": "migration-1",
            "sourceDigest": digest(&source),
            "sourceSessionId": crate::migration::SESSION,
            "ownershipTransferId": "transfer-1",
            "createdAt": "2026-09-09T12:00:00+00:00",
            "completionEvidenceId": "completion-journal-1",
        })
    );
    let session = json!({"session_id": crate::migration::SESSION, "state": {}});
    assert_eq!(json!(first.session()), session);
    let map = crate::state::map(source.clone());
    let later = order.apply(&map, &digest(&source), at("2026-09-10T12:00:00Z"));
    let later = json!(later.unwrap().json());
    assert_eq!(
        later["data"]["migration"]["createdAt"],
        "2026-09-10T12:00:00+00:00"
    );
    assert_eq!(
        later["data"]["completionReceipts"]["done"]["completedAt"],
        COMPLETED_AT
    );
    let new = json!(first.json());
    assert!(refused(&new, &migration()).contains("never a v2 source"));
}

#[test]
fn test_rfc3339_z_existing_delivery_uses_shared_portable_parser() {
    let mut raw = finished("succeeded", true, false);
    for part in ["terminalResults", "completionReceipts"] {
        raw["data"][part]["c"]["completedAt"] = "2024-01-01T00:00:00Z".into();
        raw["data"][part]["c"]["resultExpiresAt"] = "2024-01-01T00:01:00z".into();
    }
    let mut state = read(&raw);
    assert_eq!(json!(state.json()), raw);
    assert_eq!(state.expire(now()).unwrap(), 1);
    let data = &json!(state.json())["data"];
    assert_eq!(data["terminalResults"], json!({}));
    let mut receipt = raw["data"]["completionReceipts"]["c"].clone();
    receipt["resultState"] = "unavailable".into();
    receipt["resultUnavailableAt"] = "2026-09-09T12:00:00+00:00".into();
    assert_eq!(data["completionReceipts"]["c"], receipt);
}

#[test]
fn test_legacy_source_rejects_shared_v2_fields_even_when_empty() {
    for version in OLD_VERSIONS {
        for field in ["terminalResults", "completionReceipts", "historyBinding"] {
            for value in [json!({}), json!(null)] {
                let mut source = source();
                source["schemaVersion"] = version.into();
                source["data"][field] = value;
                let error = refused(&source, &migration());
                assert!(error.contains("Legacy state must not contain"), "{error}");
            }
        }
    }
}
