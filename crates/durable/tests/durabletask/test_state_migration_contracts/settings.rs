//! The source, its digest, the names and the limits of a migration.

use std::time::Duration;

use agent_framework_durable::StateCapacityError;
use agent_framework_durable::state::Migration;
use serde_json::{Value, json};

use crate::migration::{
    SESSION, apply, custom, data, digest, inputs, message, migration, now, place, proven, refused,
    source,
};
use crate::state::map;

#[test]
fn test_source_digest_uses_complete_strict_canonical_utf8_json() {
    let source = json!({
        "schemaVersion": "1.1.0",
        "data": {"conversationHistory": [], "future": ["é", "雪", 0, false]},
    });
    // The digests of the Python program.
    let expected = "7f60beea7717447ac096fcfc1e47f81ab078ad330f6e9ef0dabd43fc9a4f2912";
    assert_eq!(digest(&source), expected);
    let reordered: Value = serde_json::from_str(
        r#"{"data": {"future": ["\u00e9", "雪", 0, false], "conversationHistory": []}, "schemaVersion": "1.1.0"}"#,
    )
    .unwrap();
    assert_eq!(digest(&reordered), expected);
    let mut other = reordered;
    other["data"]["future"] = json!([false, 0, "雪", "é"]);
    assert_ne!(digest(&other), expected);
    // Python writes some numbers with a sign and two digits, and letters without a picture as a code.
    let special = json!({"numbers": [
        1e16, 1e15, 1.5e-7, 0.0001, 0.00001, -0.0, 1.0, 123.456, 1e300, -2.5e-300, u64::MAX, i64::MIN,
    ], "text": "\u{1}\n\t\"\\/\u{7f}\u{2028}😀"});
    assert_eq!(
        digest(&special),
        "3193b23e699ec3ec624e7c9c267ad5a2d80b33ab9632fe91fb84e3fa32b760d6"
    );
}

#[test]
fn test_migration_is_legacy_only() {
    let versions = [
        "1.0",
        "1.3.0",
        "1.2.1",
        "1.2.0-preview",
        "2.0.0",
        "2.3.0",
        "3.0.0",
        "1",
    ];
    for version in versions
        .map(Value::from)
        .into_iter()
        .chain([json!(null), json!(true)])
    {
        let mut source = source();
        source["schemaVersion"] = version;
        assert!(refused(&source, &migration()).contains("only legacy"));
    }
}

#[test]
fn test_source_digest_must_match_the_unmodified_snapshot() {
    for digest in [
        "a".repeat(64),
        "A".repeat(64),
        "short".to_owned(),
        String::new(),
    ] {
        let error = migration().apply(&map(source()), &digest, now());
        assert!(error.unwrap_err().message().contains("source_digest"));
    }
}

#[test]
fn test_parent_identifiers_must_be_nonblank_strings() {
    for blank in ["", " "] {
        for (field, order) in [
            ("source_session_id", Migration::new(blank, "m", "t")),
            ("migration_id", Migration::new("s", blank, "t")),
            ("ownership_transfer_id", Migration::new("s", "m", blank)),
        ] {
            assert!(refused(&source(), &order).contains(field));
        }
    }
}

#[test]
fn test_grace_and_resolved_budget_must_be_positive_nonbool_integers() {
    let order = migration().with_delivery_window(Duration::ZERO);
    assert!(refused(&source(), &order).contains("delivery_window_seconds"));
    let order = migration().with_max_bytes(0);
    assert!(refused(&source(), &order).contains("max_state_bytes"));
}

#[test]
fn test_grace_overflow_is_rejected_even_without_a_recorded_response() {
    let source = json!({"schemaVersion": "1.0.0", "data": {"conversationHistory": []}});
    apply(&source, &migration()).unwrap();
    // The second one ends after the year 9999.
    for window in [Duration::MAX, Duration::from_secs(400_000_000_000)] {
        let error = refused(&source, &migration().with_delivery_window(window));
        assert!(error.contains("bounded grace"), "{error}");
    }
}

#[test]
fn test_reserved_migration_metadata_is_not_silently_overwritten() {
    let mut source = source();
    source["data"]["migration"] = json!({"unknown-owner": [1]});
    assert!(refused(&source, &migration()).contains("reserved migration metadata"));
}

#[test]
fn test_budget_includes_metadata_receipts_mailbox_session_and_ascii_escaped_unknowns_without_pruning()
 {
    let mut source = source();
    source["data"]["ingestedPositions"] = json!({"upstream": 3});
    source["futureRoot"] = json!({"unicode": "雪😀".repeat(20)});
    let messages = [
        message(1, "upstream", "accepted"),
        message(3, "upstream", "accepted"),
        custom("complete original accepted input"),
    ];
    let places = json!([place("upstream", 1), place("upstream", 3), null]);
    let order = proven(&source).with_inputs(inputs(&source, &messages, Some(places)));
    let state = apply(&source, &order).unwrap();
    // The budget of this program counts the bytes that it writes.
    let size = json!(state.json()).to_string().len() as u64;
    assert_eq!(
        apply(&source, &order.clone().with_max_bytes(size)).unwrap(),
        state
    );
    let error = apply(&source, &order.with_max_bytes(size - 1)).unwrap_err();
    let error = StateCapacityError::of(&error).unwrap();
    assert_eq!((error.size, error.floor), (size, size));
    assert_eq!((error.budget, error.target), (size - 1, size - 1));
    let new = json!(state.json());
    assert_eq!(
        new["data"]["conversationHistory"],
        source["data"]["conversationHistory"]
    );
    assert_eq!(new["data"].get("truncation"), None);
}

/// A state without a conversation needs no proof.
#[test]
fn test_unbounded_migration_skips_only_outer_size_encoding() {
    let source = json!({"schemaVersion": "1.1.0", "data": {}});
    for order in [migration(), migration().with_max_bytes(1_000_000)] {
        let data = data(&source, &order);
        assert_eq!(data["session"], json!({"session_id": SESSION, "state": {}}));
        assert_eq!(data["conversationHistory"], json!([]));
    }
}
