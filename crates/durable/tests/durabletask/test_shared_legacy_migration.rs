//! Port of `test_shared_legacy_migration.py`: the published old versions, and what the new state keeps of them.

use agent_framework_core::types::Message;
use agent_framework_durable::state::{Migration, message_identity};
use agent_framework_durable::{DurableRunRequest, SavedState, StateCapacityError};
use chrono::TimeDelta;
use serde_json::{Value, json};

use crate::migration::{
    COMPLETED_AT, END, OLD, OLD_VERSIONS, SESSION, answer, apply, custom, data, digest, entry,
    failed, inputs, known, message, migration, now, place, refused, source, with_end, with_history,
    with_turns,
};
use crate::moved::{Program, order};

fn name(message: &Message) -> String {
    message_identity(message).unwrap()
}

/// A request without an answer, with a message of this id.
fn pending(id: &str) -> Value {
    with_history(json!([
        {"$type": "request", "messages": [{"role": "user", "messageId": id, "contents": []}]},
    ]))
}

#[test]
fn test_empty_published_legacy_state_migrates_without_inventing_completions() {
    for version in OLD_VERSIONS {
        for data in [json!({}), json!({"conversationHistory": []})] {
            let source = json!({"schemaVersion": version, "data": data});
            let state = apply(&source, &migration()).unwrap();
            let new = json!(state.json());
            assert_eq!(new["schemaVersion"], "2.0.0");
            assert_eq!(new["data"]["terminalResults"], json!({}));
            assert_eq!(new["data"]["completionReceipts"], json!({}));
            assert_eq!(new["data"]["conversationHistory"], json!([]));
            assert_eq!(
                new["data"]["session"],
                json!({"session_id": SESSION, "state": {}})
            );
            assert_eq!(state.response("not-completed", now()).unwrap(), None);
        }
    }
}

#[test]
fn test_simple_legacy_reads_remain_detached_without_backfilling() {
    for version in OLD_VERSIONS {
        for kind in ["response", "errorResponse"] {
            let mut source = with_history(json!([answer(
                kind,
                json!([{"$type": "text", "text": "retained"}])
            )]));
            source["schemaVersion"] = version.into();
            let SavedState::Legacy(state) = SavedState::from_json(source.clone()).unwrap() else {
                panic!("an old state");
            };
            let answer = state.response("done").unwrap().unwrap();
            assert_eq!(answer.text(), "retained");
            let status = answer.additional_properties.get("durable_status");
            assert_eq!(
                status.is_some_and(|status| status == "error"),
                kind == "errorResponse"
            );
            assert_eq!(state.schema_version(), version);
            assert_eq!(json!(state.json()), source);
        }
    }
}

#[test]
fn test_known_failures_use_shared_records_and_controlled_grace() {
    let mut silent = answer("errorResponse", json!([]));
    silent["messages"] = json!([]);
    for entry in [
        silent,
        answer("errorResponse", json!([{"$type": "text", "text": ""}])),
        answer(
            "errorResponse",
            json!([{"$type": "error", "errorCode": "response_expired"}]),
        ),
        answer(
            "response",
            json!([{"$type": "error", "message": "failed", "errorCode": "provider"}]),
        ),
    ] {
        let source = with_history(json!([entry]));
        let order = with_turns(&source, &[failed("done")]);
        let mut state = apply(&source, &order).unwrap();
        let new = json!(state.json())["data"].clone();
        assert_eq!(
            new["terminalResults"],
            json!({"done": with_end(failed("done"))})
        );
        let mut receipt = json!({
            "correlationId": "done", "outcome": "failed", "completedAt": COMPLETED_AT,
            "resultExpiresAt": END, "resultState": "available",
        });
        assert_eq!(new["completionReceipts"], json!({"done": receipt}));
        assert_eq!(
            new["conversationHistory"],
            source["data"]["conversationHistory"]
        );

        let later = now() + TimeDelta::minutes(1);
        state.expire(later).unwrap();
        receipt["resultState"] = "unavailable".into();
        receipt["resultUnavailableAt"] = END.into();
        let new = json!(state.json())["data"].clone();
        assert_eq!(new["completionReceipts"], json!({"done": receipt}));
        let answer = state.response("done", later).unwrap().unwrap();
        assert_eq!(
            answer.additional_properties["durable_status"],
            "already_completed"
        );
        assert_eq!(answer.additional_properties["durable_outcome"], "failed");
    }
}

#[test]
fn test_migration_imports_originals_without_recording_new_completions() {
    let source = with_history(json!([
        entry("errorResponse", "done", "a"),
        entry("errorResponse", "other", "b"),
    ]));
    let data = data(
        &source,
        &with_turns(&source, &[failed("done"), failed("other")]),
    );
    let expected = json!({"done": with_end(failed("done")), "other": with_end(failed("other"))});
    assert_eq!(data["terminalResults"], expected);
}

#[test]
fn test_ambiguous_outcomes_reject_even_with_complete_input_journal() {
    let mut tool = answer(
        "response",
        json!([{"$type": "error", "message": "tool failed"}]),
    );
    tool["messages"][0]["role"] = "tool".into();
    for entry in [
        answer("response", json!([])),
        answer("response", json!([{"$type": "text", "text": "success"}])),
        answer("response", json!([{"$type": "text", "text": "failed"}])),
        answer("response", json!([{"$type": "text", "text": ""}])),
        answer(
            "response",
            json!([{"$type": "error", "errorCode": "response_expired"}]),
        ),
        tool,
    ] {
        let mut source = with_history(json!([entry]));
        source["data"]["ingestedPositions"] = json!({"upstream": 3});
        let messages = [
            message(1, "upstream", "accepted"),
            message(3, "upstream", "accepted"),
        ];
        let places = json!([place("upstream", 1), place("upstream", 3)]);
        let list = inputs(&source, &messages, Some(places));
        let error = refused(&source, &migration().with_inputs(list));
        for part in [
            "authoritative completion evidence",
            "new session generation",
        ] {
            assert!(error.contains(part), "{error}");
        }
    }
}

#[test]
fn test_a_duplicate_correlation_cannot_hide_an_ambiguous_response() {
    let (failure, unclear) = (
        answer("errorResponse", json!([])),
        answer("response", json!([])),
    );
    for history in [json!([failure, unclear]), json!([unclear, failure])] {
        let error = refused(&with_history(history), &migration());
        assert!(
            error.contains("authoritative completion evidence"),
            "{error}"
        );
    }
}

#[test]
fn test_missing_response_identity_is_not_silently_discarded() {
    let mut entry = answer("errorResponse", json!([]));
    entry.as_object_mut().unwrap().remove("correlationId");
    let source = with_history(json!([entry]));
    let error = refused(&source, &with_turns(&source, &[failed("done")]));
    assert!(error.contains("correlationId"), "{error}");
}

#[test]
fn test_input_journal_cannot_replace_potentially_lost_completions() {
    let mut cut = with_history(json!([]));
    cut["data"]["truncation"] =
        json!({"evictedMessageCount": 1, "firstEvictedAt": OLD, "lastEvictedAt": OLD});
    let compacted =
        with_history(json!([{"$type": "compaction", "createdAt": OLD, "messages": []}]));
    for mut source in [cut, compacted] {
        source["data"]["ingestedPositions"] = json!({"upstream": 3});
        let places = json!([place("upstream", 3)]);
        let list = inputs(&source, &[message(3, "upstream", "accepted")], Some(places));
        let error = refused(&source, &migration().with_inputs(list));
        assert!(
            error.contains("authoritative completion evidence"),
            "{error}"
        );
    }
}

#[test]
fn test_no_unpublished_legacy_or_version_two_source_is_migrated() {
    let versions = ["1.0.1", "1.3.0", "1.99.99", "2.0.0", "2.1.0", "3.0.0"];
    for version in versions
        .map(Value::from)
        .into_iter()
        .chain([json!(null), json!(true)])
    {
        let mut source = with_history(json!([]));
        source["schemaVersion"] = version;
        let error = refused(&source, &migration());
        assert!(error.contains("only legacy shared"), "{error}");
        assert!(error.contains("never a v2 source"), "{error}");
    }
}

#[test]
fn test_shared_legacy_forbids_target_only_maps_and_bindings() {
    for version in OLD_VERSIONS {
        for field in ["terminalResults", "completionReceipts", "historyBinding"] {
            let mut source = with_history(json!([]));
            source["schemaVersion"] = version.into();
            source["data"][field] = json!({});
            let error = refused(&source, &migration());
            assert!(error.contains("Legacy state must not contain"), "{error}");
        }
    }
}

#[test]
fn test_completion_authority_cannot_admit_unknown_or_missing_entry_discriminators() {
    for kind in [
        None,
        Some(json!("futureEntry")),
        Some(json!("")),
        Some(json!(true)),
    ] {
        let mut entry = answer("request", json!([]));
        entry.as_object_mut().unwrap().remove("$type");
        if let Some(kind) = kind {
            entry["$type"] = kind;
        }
        let source = with_history(json!([entry]));
        let error = refused(&source, &with_turns(&source, &[]));
        assert!(error.contains("entry"), "{error}");
    }
}

#[test]
fn test_malformed_shared_source_is_not_repaired_during_conversion() {
    for data in [
        json!({"conversationHistory": null}),
        json!({"session": null}),
        json!({"expirationTimeUtc": "bad"}),
    ] {
        refused(
            &json!({"schemaVersion": "1.1.0", "data": data}),
            &migration(),
        );
    }
}

#[test]
fn test_migration_preserves_raw_fields_session_ttl_and_detachment() {
    for end in [json!(null), json!("2027-02-03T04:05:06.123456789Z")] {
        let request = json!({
            "$type": "request", "correlationId": "pending", "createdAt": OLD,
            "messages": [{
                "role": "user", "messageId": "custom", "createdAt": OLD, "extensionData": {},
                "futureMessage": [null, false],
                "contents": [{
                    "$type": "text", "text": "", "extensionData": null, "futureContent": [u64::MAX],
                }],
            }],
            "extensionData": {},
            "futureEntry": {"opaque": [null]},
        });
        let mut response = answer("errorResponse", json!([]));
        response["usage"] =
            json!({"inputTokenCount": 0, "extensionData": {}, "futureUsage": {"x": [false, 0]}});
        let mut source = with_history(json!([request, response]));
        source["extensionData"] = json!({});
        source["futureRoot"] = json!({"unicode": "雪😀", "nested": [null]});
        source["data"]["session"] = json!({
            "session_id": SESSION, "service_session_id": "provider-thread",
            "state": {"external-store": {"key": "original", "nested": [1]}},
            "futureSession": [false, null],
        });
        source["data"]["expirationTimeUtc"] = end;
        source["data"]["ingestedPositions"] = json!({});
        source["data"]["extensionData"] = json!({});
        source["data"]["futureData"] = json!({"nested": [false, 0, null]});
        let state = apply(&source, &with_turns(&source, &[failed("done")])).unwrap();
        let new = json!(state.json());
        for (name, value) in source["data"].as_object().unwrap() {
            assert_eq!(new["data"][name], *value, "{name}");
        }
        assert_eq!(new["futureRoot"], source["futureRoot"]);
        assert_eq!(new["extensionData"], json!({}));
        assert_eq!(known(&new["data"]), json!({"custom": null}));
        assert_eq!(state.response("pending", now()).unwrap(), None);
    }
}

#[test]
fn test_full_sparse_input_journal_preserves_evicted_revisions_and_delta_behavior() {
    let first = message(1, "upstream", "accepted");
    let third = message(3, "upstream", "accepted");
    let revised = message(3, "upstream", "accepted revision");
    let mut source = pending("wf_upstream_3");
    source["data"]["ingestedPositions"] = json!({"upstream": 3});
    source["data"]["ingestedMessages"] = json!({"wf_upstream_3": [name(&third)]});
    let places = json!([
        place("upstream", 3),
        place("upstream", 1),
        place("upstream", 3)
    ]);
    let all = [revised.clone(), first.clone(), third.clone()];
    let order = with_turns(&source, &[]).with_inputs(inputs(&source, &all, Some(places)));
    let mut state = apply(&source, &order).unwrap();
    let notes = json!(state.json())["data"].clone();
    let expected = json!({
        "wf_upstream_1": [name(&first)], "wf_upstream_3": [name(&revised), name(&third)],
    });
    assert_eq!(known(&notes), expected);
    assert_eq!(
        notes["ingestedMessages"],
        source["data"]["ingestedMessages"]
    );
    assert_eq!(notes["completionReceipts"], json!({}));
    assert_eq!(notes["ingestedPositions"], json!({"upstream": 3}));

    // A new request brings all messages again, and two new ones.
    let gap = message(2, "upstream", "accepted");
    let changed = message(3, "upstream", "new revision");
    let messages = [first, third, revised, gap.clone(), changed.clone()];
    let request = json!({
        "message": "", "correlationId": "next", "contextMessages": messages,
    });
    let request = DurableRunRequest::from_json(request).unwrap();
    let new = state.new_messages(&request).unwrap();
    assert_eq!(new.messages().unwrap(), [gap.clone(), changed.clone()]);
    state.add_request(&request, &new, now()).unwrap();
    assert_eq!(state.new_messages(&request).unwrap().json().len(), 0);
    let notes = known(&json!(state.json())["data"]);
    assert_eq!(notes["wf_upstream_2"], json!([name(&gap)]));
    assert_eq!(
        notes["wf_upstream_3"].as_array().unwrap().last().unwrap(),
        &name(&changed)
    );
}

#[test]
fn test_custom_journal_establishes_revisions_without_consuming_opaque_legacy_markers() {
    let mut source = pending("custom-id");
    source["data"]["ingestedMessages"] = json!({"custom-id": null});
    let messages = [
        custom("original accepted input"),
        custom("accepted revision"),
    ];
    let order = with_turns(&source, &[]).with_inputs(inputs(&source, &messages, None));
    let data = data(&source, &order);
    assert_eq!(
        known(&data),
        json!({"custom-id": messages.map(|message| name(&message))})
    );
    assert_eq!(data["ingestedMessages"], json!({"custom-id": null}));
}

#[test]
fn test_input_journal_still_requires_complete_lossless_bound_evidence() {
    let mut source = with_history(json!([]));
    source["data"]["ingestedPositions"] = json!({"upstream": 3});
    let order = with_turns(&source, &[]);
    let places = || Some(json!([place("upstream", 3)]));
    let third = message(3, "upstream", "accepted");
    let good = inputs(&source, std::slice::from_ref(&third), places());
    apply(&source, &order.clone().with_inputs(good.clone())).unwrap();
    refused(&source, &order);
    let changes: [fn(&mut Value); 5] = [
        |list| list["sourceDigest"] = "a".repeat(64).into(),
        |list| list["complete"] = json!(false),
        |list| list["messagePositions"][0]["position"] = json!(2),
        |list| {
            for field in ["messages", "messagePositions"] {
                let first = list[field][0].clone();
                list[field].as_array_mut().unwrap().push(first);
            }
        },
        |list| list["messages"][0]["future_unrecognized_field"] = json!({"must": "survive"}),
    ];
    for change in changes {
        let mut list = good.clone();
        change(&mut list);
        refused(&source, &order.clone().with_inputs(list));
    }
    let mut other = pending("other");
    other["data"]["ingestedPositions"] = json!({"upstream": 3});
    let list = inputs(&other, &[third], places());
    refused(&other, &with_turns(&other, &[]).with_inputs(list));
}

#[test]
fn test_migration_identity_and_digest_validation_remain_required() {
    let source = with_history(json!([]));
    for (name, order) in [
        ("source_session_id", Migration::new("", "m", "t")),
        ("migration_id", Migration::new("s", "", "t")),
        ("ownership_transfer_id", Migration::new("s", "m", "")),
    ] {
        assert!(refused(&source, &order).contains(name));
    }
    let error = migration()
        .apply(&crate::state::map(source), "", now())
        .unwrap_err();
    assert!(error.message().contains("source_digest"));
}

#[test]
fn test_source_binding_metadata_and_budget_include_every_preserved_byte() {
    let mut source = with_history(json!([entry("errorResponse", "done", "b")]));
    source["future"] = "雪😀".repeat(20).into();
    let order = with_turns(&source, &[failed("done")]);
    let state = apply(&source, &order).unwrap();
    let new = json!(state.json());
    let mark = json!({
        "id": "migration-1", "sourceDigest": digest(&source), "sourceSessionId": SESSION,
        "ownershipTransferId": "transfer-1", "createdAt": "2026-09-09T12:00:00+00:00",
        "completionEvidenceId": "completion-journal-1",
    });
    assert_eq!(new["data"]["migration"], mark);
    let size = new.to_string().len() as u64;
    let error = apply(&source, &order.with_max_bytes(size - 1)).unwrap_err();
    assert_eq!(StateCapacityError::of(&error).unwrap().size, size);
}

#[test]
fn test_absent_historical_timestamp_stays_absent_while_grace_is_recorded() {
    let mut entry = answer("errorResponse", json!([]));
    entry.as_object_mut().unwrap().remove("createdAt");
    let source = with_history(json!([entry]));
    let mut original = failed("done");
    original["response"]
        .as_object_mut()
        .unwrap()
        .remove("createdAt");
    let data = data(&source, &with_turns(&source, &[original]));
    assert_eq!(data["conversationHistory"], json!([entry]));
    assert_eq!(
        data["terminalResults"]["done"]["response"].get("createdAt"),
        None
    );
    assert_eq!(
        data["completionReceipts"]["done"]["completedAt"],
        COMPLETED_AT
    );
}

#[tokio::test]
async fn test_compatibility_flag_still_requires_a_boolean() {
    for value in [json!(null), json!(0), json!(1), json!("false")] {
        let mut order = order(&source());
        order["requireKnownOutcomes"] = value;
        let text = "require_known_outcomes must be a boolean";
        Program::new(None)
            .refuse("migrate", Some(order), text)
            .await;
    }
}
