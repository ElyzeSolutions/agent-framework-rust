//! The form of the list with the results of old turns.

use super::*;

#[test]
fn test_original_response_failure_evidence_cannot_be_disguised_as_success() {
    let mut by_status = good();
    by_status["response"]["extensionData"] = json!({"durable_status": "error"});
    let mut by_content = good();
    by_content["response"]["messages"][0]["contents"] =
        json!([{"$type": "error", "message": "failed"}]);
    for original in [by_status, by_content] {
        let error = refused(&empty(), &with_turns(&empty(), &[original]));
        assert!(error.contains("conflicts"), "{error}");
    }
}

#[test]
fn test_every_completion_envelope_field_is_required() {
    for field in ["sourceDigest", "evidenceId", "complete", "results"] {
        let mut proof = turns(&empty(), &[good()]);
        proof.as_object_mut().unwrap().remove(field);
        refused(&empty(), &migration().with_turns(OldTurns::Proven(proof)));
    }
}

#[test]
fn test_completion_envelope_is_exact_complete_and_source_bound() {
    for (field, value) in [
        ("sourceDigest", json!("0".repeat(64))),
        ("evidenceId", json!(" \t")),
        ("evidenceId", json!(null)),
        ("complete", json!(false)),
        ("complete", json!(1)),
        ("complete", json!("true")),
        ("results", json!({})),
        ("results", json!(null)),
        ("results", json!([null])),
        ("extra", json!([])),
    ] {
        let mut proof = turns(&empty(), &[good()]);
        proof[field] = value;
        refused(&empty(), &migration().with_turns(OldTurns::Proven(proof)));
    }
}

#[test]
fn test_nonobject_completion_evidence_rejects() {
    for proof in [json!([]), json!(false), json!("journal")] {
        refused(&empty(), &migration().with_turns(OldTurns::Proven(proof)));
    }
}

#[test]
fn test_each_required_terminal_result_field_must_be_originally_present() {
    for field in ["correlationId", "outcome", "completedAt", "response"] {
        let mut original = good();
        original.as_object_mut().unwrap().remove(field);
        refused(&empty(), &with_turns(&empty(), &[original]));
    }
}

#[test]
fn test_malformed_terminal_results_are_not_repaired_or_disguised() {
    let core = json!([{"role": "assistant", "contents": [{"type": "text", "text": "Core"}]}]);
    for (field, value) in [
        ("correlationId", json!("")),
        ("correlationId", json!("bad\nidentity")),
        ("correlationId", json!("x".repeat(257))),
        ("outcome", json!("unknown")),
        ("outcome", json!(true)),
        ("completedAt", json!(null)),
        ("completedAt", json!("2023-01-01T00:00:00")),
        ("completedAt", json!("2024-02-30T00:00:00Z")),
        ("resultExpiresAt", json!(null)),
        ("resultExpiresAt", json!("2027-01-01T00:00:00Z")),
        ("response", json!({})),
        ("response", json!({"messages": null})),
        ("response", json!({"messages": [{"role": "future"}]})),
        ("response", json!({"messages": core})),
        ("response", json!({"messages": [], "usage": null})),
        (
            "response",
            json!({"messages": [], "extensionData": {"": "bad-key"}}),
        ),
        (
            "response",
            json!({"messages": [], "continuationToken": "not-base64"}),
        ),
        ("error", json!(null)),
    ] {
        refuse_field(field, &value);
    }
}

#[test]
fn test_failed_results_require_full_shared_error() {
    for error in [
        None,
        Some(json!({})),
        Some(json!({"code": "code"})),
        Some(json!({"code": "", "message": "failed"})),
        Some(json!({"code": "c", "message": " "})),
    ] {
        let mut original = failed("done");
        original.as_object_mut().unwrap().remove("error");
        if let Some(error) = error {
            original["error"] = error;
        }
        refused(&empty(), &with_turns(&empty(), &[original]));
    }
}

#[test]
fn test_duplicate_journal_correlations_reject_even_identical_results() {
    for second in ["succeeded", "failed"] {
        let error = refused(
            &empty(),
            &with_turns(&empty(), &[good(), result("done", second)]),
        );
        assert!(error.contains("duplicate correlationId"), "{error}");
    }
}

#[test]
fn test_every_retained_response_requires_a_matching_nonblank_journal_identity() {
    for id in [None, Some("missing-original"), Some(" ")] {
        let mut entry = answer("response", json!([]));
        entry.as_object_mut().unwrap().remove("correlationId");
        if let Some(id) = id {
            entry["correlationId"] = id.into();
        }
        let source = with_history(json!([entry]));
        refused(&source, &with_turns(&source, &[good()]));
    }
}

#[test]
fn test_grace_cannot_precede_completion_even_by_submicrosecond() {
    for at in [
        "2026-09-09T12:01:00.000000001Z",
        "2026-09-09T13:01:00.000000001+01:00",
        "2027-01-01T00:00:00Z",
    ] {
        refuse_field("completedAt", &json!(at));
    }
}

#[test]
fn test_grace_can_equal_completion_without_normalizing_original_offset_or_precision() {
    let at = "2026-09-09T13:01:00.000000000+01:00";
    let mut original = good();
    original["completedAt"] = at.into();
    let data = data(&empty(), &with_turns(&empty(), &[original]));
    assert_eq!(data["terminalResults"]["done"]["completedAt"], at);
}
