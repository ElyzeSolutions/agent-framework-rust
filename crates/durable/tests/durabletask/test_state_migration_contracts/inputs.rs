//! The proof about the messages that the agent took.

use agent_framework_core::types::{Content, Message, Role};
use agent_framework_durable::state::{Migration, message_identity};
use serde_json::{Value, json};

use crate::migration::{
    OLD_VERSIONS, apply, custom, data, inputs, known, message, place, proven, refused, source,
};

fn name(message: &Message) -> String {
    message_identity(message).unwrap()
}

/// A state that counts how far the agent read.
fn counted(positions: &Value) -> Value {
    let mut source = source();
    source["data"]["ingestedPositions"] = positions.clone();
    source
}

/// The only request of the state has this id.
fn asked(mut source: Value, id: &str) -> Value {
    source["data"]["conversationHistory"][0]["messages"][0]["messageId"] = id.into();
    source
}

/// One message at position 3, and its proof.
fn third() -> (Value, Value) {
    let source = asked(counted(&json!({"upstream": 3})), "wf_upstream_3");
    let places = json!([place("upstream", 3)]);
    let list = inputs(&source, &[message(3, "upstream", "accepted")], Some(places));
    (source, list)
}

fn order(source: &Value, list: &Value) -> Migration {
    proven(source).with_inputs(list.clone())
}

#[test]
fn test_sparse_journal_preserves_exact_revisions_not_an_inferred_prefix_after_cold_reload() {
    let mut source = counted(&json!({"upstream": 3}));
    source["data"]["conversationHistory"][0]["messages"] =
        json!([{"role": "user", "messageId": "wf_upstream_3", "contents": []}]);
    source["data"]["ingestedMessages"] = json!({"opaque": {"keep": [false, null]}});
    let first = message(1, "upstream", "accepted");
    let third = message(3, "upstream", "accepted");
    let revision = message(3, "upstream", "accepted revision");
    let places = json!([
        place("upstream", 3),
        place("upstream", 1),
        place("upstream", 3)
    ]);
    let all = [revision.clone(), first.clone(), third.clone()];
    let list = inputs(&source, &all, Some(places));
    let data = data(&source, &order(&source, &list));
    let expected = json!({
        "wf_upstream_1": [name(&first)],
        "wf_upstream_3": [name(&revision), name(&third)],
    });
    assert_eq!(known(&data), expected);
    assert_eq!(
        data["pythonIngestion"]["profile"],
        "agent-framework-python.ingestion"
    );
    assert_eq!(data["pythonIngestion"]["version"], 1);
    assert_eq!(data["ingestedPositions"], json!({"upstream": 3}));
    assert_eq!(data["ingestedMessages"], source["data"]["ingestedMessages"]);
    assert_eq!(data["migration"]["evidenceId"], "operator-journal-1");
}

#[test]
fn test_multiple_producers_allow_sparse_zero_based_and_out_of_order_journal() {
    let source = counted(&json!({"first_with_underscores": 9, "other": 0}));
    let messages = [
        message(9, "first_with_underscores", "accepted"),
        message(0, "other", "accepted"),
        custom("complete original accepted input"),
    ];
    let places = json!([place("first_with_underscores", 9), place("other", 0), null]);
    let list = inputs(&source, &messages, Some(places));
    let [first, other, own] = messages;
    let expected = json!({
        "wf_first_with_underscores_9": [name(&first)],
        "wf_other_0": [name(&other)],
        "custom-id": [name(&own)],
    });
    assert_eq!(known(&data(&source, &order(&source, &list))), expected);
}

#[test]
fn test_scalar_positions_without_complete_journal_fail_even_with_retained_messages() {
    for position in [0, 3] {
        let id = format!("wf_upstream_{position}");
        let mut source = asked(counted(&json!({"upstream": position})), &id);
        source["data"]["ingestedMessages"] = json!({id: ["a".repeat(64)]});
        let error = refused(&source, &proven(&source));
        assert!(error.contains("recorded delivery evidence"), "{error}");
        assert!(error.contains("old engine"), "{error}");
    }
}

#[test]
fn test_no_scalar_or_delivery_journal_uses_public_id_markers_without_interpreting_opaque_legacy_data()
 {
    let mut source = source();
    let messages = &mut source["data"]["conversationHistory"][0]["messages"];
    for id in ["cleared-custom", "wf_upstream_3", "already-exact"] {
        let message = json!({"role": "user", "messageId": id, "contents": []});
        messages.as_array_mut().unwrap().push(message);
    }
    source["data"]["ingestedMessages"] =
        json!({"already-exact": ["b".repeat(64), "a".repeat(64)], "old-marker": null});
    let data = data(&source, &proven(&source));
    let expected = json!({
        "already-exact": null, "custom-id": null, "cleared-custom": null, "wf_upstream_3": null,
    });
    assert_eq!(known(&data), expected);
    assert_eq!(data["ingestedMessages"], source["data"]["ingestedMessages"]);
}

#[test]
fn test_anonymous_legacy_request_ids_are_preserved_without_receipts() {
    for id in [None, Some(""), Some(" ")] {
        let mut source = asked(source(), id.unwrap_or_default());
        if id.is_none() {
            let message = &mut source["data"]["conversationHistory"][0]["messages"][0];
            message.as_object_mut().unwrap().remove("messageId");
        }
        let data = data(&source, &proven(&source));
        assert_eq!(data.get("pythonIngestion"), None);
        assert_eq!(
            data["conversationHistory"],
            source["data"]["conversationHistory"]
        );
    }
}

#[test]
fn test_complete_custom_journal_establishes_content_sensitive_revisions_without_interpreting_opaque_data()
 {
    let mut source = source();
    source["data"]["ingestedMessages"] = json!({"custom-id": null});
    let messages = [custom("original"), custom("revision")];
    let list = inputs(&source, &messages, None);
    let data = data(&source, &order(&source, &list));
    assert_eq!(
        known(&data),
        json!({"custom-id": messages.map(|message| name(&message))})
    );
    assert_eq!(data["ingestedMessages"], json!({"custom-id": null}));
}

#[test]
fn test_evidence_binding_envelope_completeness_and_extra_fields_are_validated() {
    let (source, good) = third();
    apply(&source, &order(&source, &good)).unwrap();
    for (field, value) in [
        ("sourceDigest", json!("a".repeat(64))),
        ("evidenceId", json!(" ")),
        ("evidenceId", json!(null)),
        ("complete", json!(false)),
        ("complete", json!(1)),
        ("complete", json!("true")),
        ("messages", json!({})),
        ("extra", json!([])),
    ] {
        let mut list = good.clone();
        list[field] = value;
        let error = refused(&source, &order(&source, &list));
        assert!(error.contains("Recorded delivery evidence"), "{error}");
    }
}

#[test]
fn test_all_evidence_fields_are_required() {
    let source = source();
    for field in ["sourceDigest", "evidenceId", "complete", "messages"] {
        let mut list = inputs(&source, &[], None);
        list.as_object_mut().unwrap().remove(field);
        let error = refused(&source, &order(&source, &list));
        let expected = "requires exactly sourceDigest, evidenceId, complete and messages";
        assert!(error.contains(expected), "{error}");
    }
}

#[test]
fn test_evidence_explicit_producer_set_and_maxima_must_match() {
    let source = counted(&json!({"upstream": 3}));
    let cases: [&[(&str, u32)]; 5] = [
        &[],
        &[("upstream", 1)],
        &[("upstream", 4)],
        &[("other", 3)],
        &[("upstream", 3), ("extra", 0)],
    ];
    for case in cases {
        let messages = case.iter().map(|(from, at)| message(*at, from, "accepted"));
        let messages: Vec<_> = messages.chain([custom("complete input")]).collect();
        let places = case.iter().map(|(from, at)| place(from, *at));
        let places: Value = places.chain([Value::Null]).collect();
        let list = inputs(&source, &messages, Some(places));
        let error = refused(&source, &order(&source, &list));
        assert!(error.contains("producers and maximum positions"), "{error}");
    }
}

#[test]
fn test_all_legacy_cursor_entries_require_named_producers_and_nonbool_nonnegative_ints() {
    for positions in [
        json!(null),
        json!([]),
        json!(false),
        json!({"upstream": true}),
        json!({"upstream": -1}),
        json!({"upstream": 1.5}),
        json!({"upstream": "3"}),
        json!({"": 0}),
        json!({" ": 0}),
    ] {
        let source = counted(&positions);
        let list = inputs(&source, &[], Some(json!([])));
        let error = refused(&source, &order(&source, &list)).to_lowercase();
        let is_named = ["ingestedposition", "ingested position"];
        assert!(is_named.iter().any(|name| error.contains(name)), "{error}");
    }
}

#[test]
fn test_migration_rejects_oversized_position_without_mutating_source() {
    let source = counted(&json!({"upstream": 1_u64 << 63}));
    assert!(refused(&source, &crate::migration::migration()).contains("Int64"));
}

#[test]
fn test_evidence_rejects_missing_blank_and_nonstring_public_ids() {
    let (source, good) = third();
    for id in [json!(null), json!(""), json!("  "), json!(true), json!(7)] {
        let mut list = good.clone();
        list["messages"][0]["message_id"] = id;
        let error = refused(&source, &order(&source, &list));
        assert!(
            error.contains("message_id must be a nonblank string"),
            "{error}"
        );
    }
}

#[test]
fn test_nonblank_public_ids_are_opaque_to_explicit_position_attribution() {
    for id in [
        "wf_upstream_-1",
        "wf_upstream_true",
        "wf__3",
        "wf_upstream_3\n",
        "wf_other_99",
        "custom-id",
    ] {
        let source = asked(counted(&json!({"upstream": 3})), id);
        let mut original = custom("complete original accepted input");
        original.message_id = Some(id.into());
        let places = json!([place("upstream", 3)]);
        let list = inputs(&source, std::slice::from_ref(&original), Some(places));
        let data = data(&source, &order(&source, &list));
        assert_eq!(data["ingestedPositions"], json!({"upstream": 3}));
        assert_eq!(known(&data), json!({id: [name(&original)]}));
        assert_eq!(
            data["conversationHistory"],
            source["data"]["conversationHistory"]
        );
    }
}

#[test]
fn test_exact_duplicate_evidence_is_rejected_but_revisions_are_not() {
    let (source, _) = third();
    let one = message(3, "upstream", "accepted");
    let places = json!([place("upstream", 3), place("upstream", 3)]);
    let list = inputs(&source, &[one.clone(), one], Some(places));
    let error = refused(&source, &order(&source, &list));
    assert!(
        error.contains("duplicate message ID/fingerprint"),
        "{error}"
    );
}

#[test]
fn test_journal_never_hashes_a_lossy_or_malformed_message_projection() {
    let (source, good) = third();
    for (field, value) in [
        (
            "future_unrecognized_message_field",
            json!({"must-not-disappear": [1]}),
        ),
        ("contents", json!({})),
        ("contents", json!([{"type": ""}])),
        ("role", json!("")),
    ] {
        let mut list = good.clone();
        list["messages"][0][field] = value;
        let error = refused(&source, &order(&source, &list));
        assert!(
            error.contains("Recorded delivery evidence"),
            "{field}: {error}"
        );
    }
    let mut list = good;
    list["messages"][0]["raw_representation"] = json!({"must-not-disappear": [1]});
    refused(&source, &order(&source, &list));
}

#[test]
fn test_journal_fingerprints_cover_complete_canonical_inputs() {
    let labels = || json!({"labels": ["original", "different"]});
    let changes: [fn(&mut Message, Value); 5] = [
        |message, _| message.author_name = Some("different".into()),
        |message, _| message.role = Role::ASSISTANT,
        |message, _| message.contents[0].kind = Content::text("different").kind,
        |message, labels| {
            message
                .additional_properties
                .insert("nested".to_owned(), labels);
        },
        |message, labels| {
            let properties = &mut message.contents[0].additional_properties;
            properties.insert("nested".to_owned(), labels);
        },
    ];
    let source = counted(&json!({"upstream": 3}));
    for change in changes {
        let original = message(3, "upstream", "accepted");
        let mut changed = original.clone();
        change(&mut changed, labels());
        let own = custom("complete original accepted input");
        let places = json!([place("upstream", 3), place("upstream", 3), null]);
        let names = json!({
            "wf_upstream_3": [name(&original), name(&changed)], "custom-id": [name(&own)],
        });
        let list = inputs(&source, &[original, changed, own], Some(places));
        assert_eq!(known(&data(&source, &order(&source, &list))), names);
    }
}

#[test]
fn test_unversioned_legacy_ingested_messages_are_arbitrary_opaque_json() {
    let a = "a".repeat(64);
    for version in OLD_VERSIONS {
        for opaque in [
            json!(null),
            json!([]),
            json!(false),
            json!(0),
            json!("arbitrary legacy value"),
            json!({"custom": []}),
            json!({"custom": ["short"]}),
            json!({"custom": [true]}),
            json!({"custom": [a, a]}),
            json!({" ": [a]}),
            json!({"wf_upstream_3": null}),
        ] {
            let mut source = source();
            source["schemaVersion"] = version.into();
            source["data"]["ingestedMessages"] = opaque.clone();
            let data = data(&source, &proven(&source));
            assert_eq!(data["ingestedMessages"], opaque);
            assert_eq!(known(&data), json!({"custom-id": null}));
        }
    }
}

#[test]
fn test_complete_journal_must_include_every_retained_public_request_identity() {
    for id in ["custom-id", "wf_retained_7", "wf__3"] {
        let source = asked(counted(&json!({"upstream": 3})), id);
        let places = json!([place("upstream", 3)]);
        let list = inputs(&source, &[message(3, "upstream", "accepted")], Some(places));
        let error = refused(&source, &order(&source, &list));
        assert!(
            error.contains("every retained legacy request message ID"),
            "{error}"
        );
    }
}

#[test]
fn test_migration_rejects_reserved_python_ingestion_before_legacy_parse() {
    let profile = "agent-framework-python.ingestion";
    let messages = json!({"accepted": ["a".repeat(64)]});
    for version in OLD_VERSIONS {
        for marker in [
            json!(null),
            json!({}),
            json!({"profile": "foreign", "version": 1, "messages": messages}),
            json!({"profile": profile, "version": 1, "messages": messages}),
        ] {
            let mut source = source();
            source["schemaVersion"] = version.into();
            source["data"]["pythonIngestion"] = marker;
            // Also when the rest of the state is wrong.
            source["data"]["conversationHistory"] = json!("no list");
            let error = refused(&source, &proven(&source));
            assert!(
                error.contains("reserved pythonIngestion metadata"),
                "{error}"
            );
        }
    }
}

#[test]
fn test_journal_revision_membership_is_linear_and_preserves_encounter_order() {
    let source = source();
    let messages: Vec<_> = (0..64_u32)
        .rev()
        .flat_map(|revision| {
            ["custom-id", "another-id"].map(|id| {
                let mut message = custom(&format!("revision-{revision}"));
                message.message_id = Some(id.into());
                message
            })
        })
        .collect();
    let mut list = inputs(&source, &messages, None);
    let names = |id: &str| -> Vec<String> {
        let own = messages
            .iter()
            .filter(|message| message.message_id.as_deref() == Some(id));
        own.map(name).collect()
    };
    let expected = json!({"custom-id": names("custom-id"), "another-id": names("another-id")});
    assert_eq!(known(&data(&source, &order(&source, &list))), expected);
    let first = list["messages"][0].clone();
    list["messages"].as_array_mut().unwrap().push(first);
    let error = refused(&source, &order(&source, &list));
    assert!(
        error.contains("duplicate message ID/fingerprint"),
        "{error}"
    );
}
