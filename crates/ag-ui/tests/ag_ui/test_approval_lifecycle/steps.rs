//! Questions, and the steps of one approval.

use agent_framework_ag_ui::{ApprovalError, ApprovalOwner, ApprovalStatus, ApprovalStore};
use agent_framework_core::types::Content;

use crate::logs::logs_of;
use crate::support::*;

#[test]
fn test_approval_status_owns_terminal_and_retention_semantics() {
    use ApprovalStatus::*;
    for (status, is_over, can_be_forgotten) in [
        (Pending, false, false),
        (Claimed, false, false),
        (Executing, false, false),
        (Settled, true, true),
        (Rejected, true, true),
        (Cancelled, true, true),
        (Expired, true, true),
        (Indeterminate, true, false),
    ] {
        assert_eq!(status.is_over(), is_over, "{status}");
        assert_eq!(status.can_be_forgotten(), can_be_forgotten, "{status}");
    }
}

#[test]
fn test_local_approval_crosses_lifecycle_before_execution_and_settlement() {
    use ApprovalStatus::*;
    let store = ApprovalStore::new();
    let arguments = r#"{"city":"Seattle"}"#;
    let asked = ask(&store, "thread-1", "1", arguments);
    let mut seen = vec![asked.status];

    let permit = claim(&store, "thread-1", yes("1", arguments));
    seen.push(status(&store, asked.id));
    let outcome = execute(&store, &permit, || {
        seen.push(status(&store, asked.id));
        Some(Content::function_result("call-1", "Sunny"))
    });
    seen.push(status(&store, asked.id));

    assert_eq!(seen, [Pending, Claimed, Executing, Settled]);
    let outcome = outcome.unwrap().unwrap();
    assert_eq!(
        outcome.results,
        [Content::function_result("call-1", "Sunny")]
    );
}

#[test]
fn test_registration_keeps_trusted_aliases_and_projection_metadata_in_lifecycle() {
    let store = ApprovalStore::new();
    let sibling = object(&json!({
        "type": "function_approval_request",
        "id": "sibling-request",
        "function_call": {
            "type": "function_call",
            "call_id": "sibling-call",
            "name": "write_record",
            "arguments": r#"{"value":"second"}"#,
        },
    }));
    let mut asked = question("thread-1", "1", r#"{"value":"first"}"#);
    asked.owner = ApprovalOwner::Hosted;
    asked.interrupt_id = "call-1".into();
    asked.aliases = vec!["request-1".into()];
    asked.siblings = vec![sibling.clone()];
    asked.server_label = Some("hosted-tools".into());
    let asked = store.ask(asked).unwrap();

    assert_eq!(
        store.find_open(&at("thread-1"), "request-1"),
        Some(asked.clone())
    );
    assert_eq!(store.waiting(&at("thread-1"), false), ["call-1"]);
    assert_eq!(asked.question.siblings, [sibling]);
    assert_eq!(asked.question.server_label.as_deref(), Some("hosted-tools"));
}

#[test]
fn test_registration_uses_one_owner_based_lifecycle_operation() {
    use ApprovalOwner::*;
    for owner in [Local, Hosted, Deferred, Unavailable] {
        let store = ApprovalStore::new();
        let mut asked = question("thread-primary", "1", r#"{"value":"first"}"#);
        asked.owner = owner;
        asked.threads.push(at("thread-provider"));
        asked.aliases = vec!["request-1".into()];
        asked.server_label = (owner == Hosted).then(|| "hosted-tools".into());
        let asked = store.ask(asked).unwrap();

        assert_eq!(asked.question.owner, owner);
        let known = Some(asked);
        assert_eq!(store.find_open(&at("thread-primary"), "request-1"), known);
        assert_eq!(store.find_open(&at("thread-provider"), "approval-1"), known);
    }
}

#[test]
fn test_transition_telemetry_covers_lifecycle_without_sensitive_payloads() {
    let secret = "sensitive-value";
    let ((), lines) = logs_of(|| {
        let store = ApprovalStore::new();
        let arguments = format!(r#"{{"value":"{secret}"}}"#);
        ask(&store, "thread-settled", "settled", &arguments);
        let permit = claim(&store, "thread-settled", yes("settled", &arguments));
        done(&store, &permit, "call-settled", "done");
        decide(&store, "thread-settled", &[yes("settled", &arguments)]).unwrap();

        ask(&store, "thread-rejected", "rejected", "{}");
        decide(&store, "thread-rejected", &[no("rejected", "{}")]).unwrap();
        ask(&store, "thread-cancelled", "cancelled", "{}");
        let cancelled = ["approval-cancelled".to_owned()];
        store
            .decide(&at("thread-cancelled"), &[], &cancelled)
            .unwrap();
        ask(&store, "thread-expired", "expired", "{}");
        store
            .expire(&at("thread-expired"), &["approval-expired".to_owned()])
            .unwrap();

        let uncertain = ask(&store, "thread-uncertain", "uncertain", "{}");
        let permit = claim(&store, "thread-uncertain", yes("uncertain", "{}"));
        assert_eq!(execute(&store, &permit, || None), Ok(None));
        assert_eq!(status(&store, uncertain.id), ApprovalStatus::Indeterminate);
        let missing = decide(&store, "thread-missing", &[yes("missing", "{}")]);
        assert_eq!(missing, Err(ApprovalError::Missing));

        let small = ApprovalStore::new().max_entries(1).unwrap();
        ask(&small, "thread-1", "1", "{}");
        let full = small.ask(question("thread-2", "2", "{}"));
        assert_eq!(full, Err(ApprovalError::Full));
    });

    for event in [
        "registration",
        "claim",
        "execution_start",
        "settlement",
        "rejection",
        "cancellation",
        "duplicate",
        "expiration",
        "indeterminate_recovery",
        "authority_failure",
        "capacity_failure",
    ] {
        let text = format!("\"{event}\"");
        assert!(
            lines.iter().any(|line| line.contains(&text)),
            "{event}: {lines:#?}"
        );
    }
    assert!(!lines.join("\n").contains(secret));
}

#[test]
fn test_claim_and_settlement_conflicts_have_typed_outcomes() {
    let store = ApprovalStore::new();
    ask(&store, "thread-1", "1", "{}");
    let permit = claim(&store, "thread-1", yes("1", "{}"));

    let again = decide(&store, "thread-1", &[yes("1", "{}")]);
    let claimed = ApprovalStatus::Claimed;
    assert_eq!(again, Err(ApprovalError::NotPending(claimed)));
    let result = Content::function_result("call-1", "done");
    let settled = store.settle(&permit, vec![result]);
    assert_eq!(settled, Err(ApprovalError::NotExecuting(claimed)));
}

#[test]
fn test_claim_can_be_released_before_execution_only_with_explicit_safe_policy() {
    let store = ApprovalStore::new();
    let asked = ask(&store, "thread-1", "1", "{}");
    let permit = claim(&store, "thread-1", yes("1", "{}"));

    store.release(&permit, true).unwrap();
    let again = claim(&store, "thread-1", yes("1", "{}"));

    assert_eq!(again.approval, asked.id);
    assert_eq!(status(&store, asked.id), ApprovalStatus::Claimed);
    // Nobody can give back what has started.
    store.begin(&again, ApprovalOwner::Local).unwrap();
    let released = store.release(&again, true);
    assert_eq!(
        released,
        Err(ApprovalError::NotClaimed(ApprovalStatus::Executing))
    );
}

#[test]
fn test_recovering_execution_without_a_result_becomes_indeterminate() {
    let store = ApprovalStore::new();
    let asked = ask(&store, "thread-1", "1", "{}");
    let permit = claim(&store, "thread-1", yes("1", "{}"));
    store.begin(&permit, ApprovalOwner::Local).unwrap();

    assert!(!store.recover(&permit));
    assert_eq!(status(&store, asked.id), ApprovalStatus::Indeterminate);
    let again = decide(&store, "thread-1", &[yes("1", "{}")]);
    assert_eq!(again, Err(ApprovalError::Uncertain));
}

#[test]
fn test_settled_raw_call_id_can_be_reused_for_a_new_occurrence() {
    let store = ApprovalStore::new();
    let (first, second) = (r#"{"value":"first"}"#, r#"{"value":"second"}"#);
    let one = ask(&store, "thread-1", "shared", first);
    let permit = claim(&store, "thread-1", yes("shared", first));
    done(&store, &permit, "call-shared", "wrote first");
    let two = ask(&store, "thread-1", "shared", second);

    assert_ne!(one.id, two.id);
    assert_eq!(status(&store, one.id), ApprovalStatus::Settled);
    assert_eq!(status(&store, two.id), ApprovalStatus::Pending);
}

#[test]
fn test_identical_accepted_retry_returns_retained_outcome_without_execution() {
    for result in [
        "wrote first",
        "before [APPROVAL_PENDING] after",
        "[APPROVAL_PENDING]",
    ] {
        let store = ApprovalStore::new();
        let arguments = r#"{"value":"first"}"#;
        let asked = ask(&store, "thread-1", "1", arguments);
        let permit = claim(&store, "thread-1", yes("1", arguments));
        let outcome = done(&store, &permit, "call-1", result);

        let again = decide(&store, "thread-1", &[yes("1", arguments)]).unwrap();

        assert_eq!(again.permits, []);
        assert_eq!(again.kept, [outcome]);
        assert_eq!(status(&store, asked.id), ApprovalStatus::Settled);
        let started = store.begin(&permit, ApprovalOwner::Local);
        assert_eq!(
            started,
            Err(ApprovalError::NotClaimed(ApprovalStatus::Settled))
        );
    }
}
