//! Saved states that no program may accept.

use agent_framework_durable::SavedState;
use serde_json::{Value, json};

const DONE: &str = "2026-09-11T10:00:00Z";

fn state(version: &str, data: &Value) -> Value {
    let mut all = json!({"conversationHistory": []});
    if version == "2.0.0" {
        all["terminalResults"] = json!({});
        all["completionReceipts"] = json!({});
    }
    for (name, value) in data.as_object().unwrap() {
        all[name] = value.clone();
    }
    json!({"schemaVersion": version, "data": all})
}

fn is_valid(version: &str, data: &Value) -> bool {
    SavedState::from_json(state(version, data)).is_ok()
}

#[test]
fn revised_transcript_rejects_invalid_present_correlation() {
    for (kind, id) in [
        ("request", ""),
        ("response", "   "),
        ("errorResponse", "id\u{1}"),
    ] {
        let entry = json!({"$type": kind, "correlationId": id});
        assert!(!is_valid("2.0.0", &json!({"conversationHistory": [entry]})));
    }
}

#[test]
fn revised_transcript_allows_missing_correlation_but_compaction_forbids_it() {
    let one = |entry: Value| is_valid("2.0.0", &json!({"conversationHistory": [entry]}));
    assert!(one(json!({"$type": "request"})));
    assert!(one(json!({"$type": "compaction"})));
    assert!(!one(
        json!({"$type": "compaction", "correlationId": "not-allowed"})
    ));
}

/// A finished turn. `with` changes a field of the result, of the receipt, or of both.
fn finished(is_gone: bool, field: &str, value: &str) -> Value {
    let end = "2026-09-12T10:00:00Z";
    let mut receipt = json!({
        "correlationId": "c",
        "outcome": "succeeded",
        "completedAt": DONE,
        "resultExpiresAt": end,
    });
    let mut result = receipt.clone();
    result["response"] = json!({"messages": []});
    receipt["resultState"] = json!(if is_gone { "unavailable" } else { "available" });
    if is_gone {
        receipt["resultUnavailableAt"] = json!(end);
    }
    receipt[field] = json!(value);
    result[field] = json!(value);
    let results = if is_gone {
        json!({})
    } else {
        json!({"c": result})
    };
    json!({"terminalResults": results, "completionReceipts": {"c": receipt}})
}

#[test]
fn revised_mailbox_requires_offset_bearing_rfc3339_timestamps() {
    for is_gone in [false, true] {
        assert!(is_valid("2.0.0", &finished(is_gone, "completedAt", DONE)));
        for (field, time) in [
            ("completedAt", "2026-09-10T05:00:03"),
            ("resultExpiresAt", "2026-09-11T10:00:03"),
        ] {
            assert!(!is_valid("2.0.0", &finished(is_gone, field, time)));
            let with_zone = format!("{time}+00:00");
            assert!(is_valid("2.0.0", &finished(is_gone, field, &with_zone)));
        }
    }
}

#[test]
fn unavailable_receipt_is_timestamp_validated_without_terminal_results() {
    let time = "2026-09-12T11:00:00";
    let gone = |time: &str| is_valid("2.0.0", &finished(true, "resultUnavailableAt", time));
    assert!(!gone(time));
    assert!(gone(&format!("{time}Z")));
}

#[test]
fn legacy_truncation_requires_offset_and_seconds() {
    let one = |first: &str| {
        let last = "2026-09-11T11:00:00Z";
        let cut = json!({"evictedMessageCount": 1, "firstEvictedAt": first, "lastEvictedAt": last});
        is_valid("1.2.0", &json!({"truncation": cut}))
    };
    assert!(one("2026-09-11T10:00:00Z"));
    assert!(!one("2026-09-11T10:00Z"));
    assert!(!one("2026-09-11T10:00:00"));
}

#[test]
fn truncation_requires_complete_valid_evidence() {
    let whole = json!({
        "evictedMessageCount": 1,
        "firstEvictedAt": DONE,
        "lastEvictedAt": DONE,
    });
    for version in ["1.2.0", "2.0.0"] {
        let one = |cut: &Value| is_valid(version, &json!({"truncation": cut}));
        assert!(one(&whole));
        assert!(!one(&json!({})));
        for field in ["evictedMessageCount", "firstEvictedAt", "lastEvictedAt"] {
            let mut part = whole.clone();
            part.as_object_mut().unwrap().remove(field);
            assert!(!one(&part), "{field}");
        }
        let mut backwards = whole.clone();
        backwards["lastEvictedAt"] = json!("2026-09-11T09:59:59Z");
        assert!(!one(&backwards));
    }
}

#[test]
fn legacy_usage_content_rejects_explicit_null_known_fields() {
    for field in [
        "inputTokenCount",
        "outputTokenCount",
        "totalTokenCount",
        "extensionData",
    ] {
        let content = json!({"$type": "usage", "usage": {field: null}});
        let message = json!({"role": "user", "contents": [content]});
        let entry = json!({"$type": "request", "messages": [message]});
        assert!(
            !is_valid("1.2.0", &json!({"conversationHistory": [entry]})),
            "{field}"
        );
    }
}
