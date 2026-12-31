//! Several decisions at once, and the same decision again.

use std::sync::Barrier;

use agent_framework_ag_ui::{ApprovalError, ApprovalStatus, ApprovalStore, QuestionState};

use crate::support::*;

const FIRST: &str = r#"{"value":"first"}"#;
const SECOND: &str = r#"{"value":"second"}"#;

#[test]
fn test_same_thread_transitions_serialize_without_blocking_an_independent_thread() {
    // Every step is one short lock without waiting inside, so another thread is never blocked by a run.
    let store = ApprovalStore::new();
    ask(&store, "thread-1", "1", "{}");
    ask(&store, "thread-2", "2", "{}");
    let start = Barrier::new(3);
    let wins = |place: &str, name: &str| {
        start.wait();
        decide(&store, place, &[yes(name, "{}")])
    };

    let (one, two, other) = std::thread::scope(|threads| {
        let one = threads.spawn(|| wins("thread-1", "1"));
        let two = threads.spawn(|| wins("thread-1", "1"));
        let other = threads.spawn(|| wins("thread-2", "2"));
        (
            one.join().unwrap(),
            two.join().unwrap(),
            other.join().unwrap(),
        )
    });

    assert_eq!(other.unwrap().permits.len(), 1);
    let (won, lost) = if one.is_ok() { (one, two) } else { (two, one) };
    assert_eq!(won.unwrap().permits.len(), 1);
    assert_eq!(
        lost,
        Err(ApprovalError::NotPending(ApprovalStatus::Claimed))
    );
}

#[test]
fn test_batch_validation_is_atomic_before_claiming_any_occurrence() {
    let store = ApprovalStore::new();
    let one = ask(&store, "tenant-a/thread-1", "1", FIRST);
    let two = ask(&store, "tenant-a/thread-1", "2", SECOND);

    let forged = [yes("1", FIRST), yes("2", r#"{"value":"forged"}"#)];
    raises(
        decide(&store, "tenant-a/thread-1", &forged),
        "arguments do not match",
    );

    assert_eq!(status(&store, one.id), ApprovalStatus::Pending);
    assert_eq!(status(&store, two.id), ApprovalStatus::Pending);
}

#[test]
fn test_mixed_batch_accounts_for_rejection_under_original_call_identity() {
    let store = ApprovalStore::new();
    let accepted = ask(&store, "thread-1", "1", FIRST);
    let rejected = ask(&store, "thread-1", "2", SECOND);

    let decided = decide(&store, "thread-1", &[yes("1", FIRST), no("2", SECOND)]).unwrap();

    let permits: Vec<_> = decided.permits.iter().map(|it| it.approval).collect();
    assert_eq!(permits, [accepted.id]);
    let rejected = store.get(rejected.id).unwrap();
    assert_eq!(rejected.status, ApprovalStatus::Rejected);
    let results = rejected.outcome.unwrap().results;
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].as_function_result().unwrap().call_id, "call-2");
}

#[test]
fn test_batch_claims_preserve_order_and_scope_reused_raw_call_ids() {
    let store = ApprovalStore::new();
    let a = ask(&store, "tenant-a/thread-1", "shared", r#"{"tenant":"a"}"#);
    let b = ask(&store, "tenant-b/thread-1", "shared", r#"{"tenant":"b"}"#);

    let permit = claim(
        &store,
        "tenant-a/thread-1",
        yes("shared", r#"{"tenant":"a"}"#),
    );

    assert_eq!(permit.approval, a.id);
    assert_ne!(a.id, b.id);
    assert_eq!(status(&store, a.id), ApprovalStatus::Claimed);
    assert_eq!(status(&store, b.id), ApprovalStatus::Pending);
}

#[test]
fn test_batch_cancellation_preserves_each_original_occurrence() {
    let store = ApprovalStore::new();
    let cancelled = ask(&store, "tenant-a/thread-1", "1", FIRST);
    let pending = ask(&store, "tenant-a/thread-1", "2", SECOND);

    let ids = ["approval-1".to_owned()];
    let decided = store.decide(&at("tenant-a/thread-1"), &[], &ids).unwrap();

    assert_eq!(status(&store, cancelled.id), ApprovalStatus::Cancelled);
    assert_eq!(status(&store, pending.id), ApprovalStatus::Pending);
    let expected = QuestionState {
        interrupt_id: "approval-1".into(),
        approval: Some(cancelled.id),
        status: Some(ApprovalStatus::Cancelled),
    };
    assert!(expected.is_over());
    assert_eq!(decided.questions, [expected]);
}

#[test]
fn test_snapshot_reconciliation_reports_terminal_pending_and_missing_occurrences() {
    let store = ApprovalStore::new();
    let settled = ask(&store, "thread-1", "settled", "{}");
    let pending = ask(&store, "thread-1", "pending", "{}");
    let permit = claim(&store, "thread-1", yes("settled", "{}"));
    let outcome = done(&store, &permit, "call-settled", "done");

    let ids = ["approval-settled", "approval-pending", "approval-missing"];
    let states = store.compare(&at("thread-1"), &ids.map(str::to_owned));

    assert_eq!(states[0], outcome.question);
    let seen: Vec<_> = states
        .iter()
        .map(|it| (it.approval, it.status, it.is_over()))
        .collect();
    let expected = [
        (Some(settled.id), Some(ApprovalStatus::Settled), true),
        (Some(pending.id), Some(ApprovalStatus::Pending), false),
        (None, None, true),
    ];
    assert_eq!(seen, expected);
    assert!(states[2].is_missing());
}

#[test]
fn test_one_occurrence_can_be_claimed_through_a_trusted_thread_alias() {
    let store = ApprovalStore::new();
    let mut asked = question("tenant-a/ag-ui-thread", "1", FIRST);
    asked.threads.push(at("tenant-a/provider-thread"));
    let known = store.ask(asked.clone()).unwrap();

    let permit = claim(&store, "tenant-a/provider-thread", yes("1", FIRST));

    assert_eq!(permit.approval, known.id);
    raises(store.ask(asked), "not pending");
    let other_name = decide(&store, "tenant-a/ag-ui-thread", &[yes("1", FIRST)]);
    raises(other_name, "not pending");
}

#[test]
fn test_accepted_retry_after_rejection_fails_as_a_conflict() {
    let store = ApprovalStore::new();
    let asked = ask(&store, "thread-1", "1", FIRST);
    decide(&store, "thread-1", &[no("1", FIRST)]).unwrap();

    let changed = decide(&store, "thread-1", &[yes("1", FIRST)]);

    raises(changed, "conflicts with the retained terminal decision");
    assert_eq!(status(&store, asked.id), ApprovalStatus::Rejected);
}

#[test]
fn test_identical_rejection_retry_returns_retained_outcome() {
    let store = ApprovalStore::new();
    let asked = ask(&store, "thread-1", "1", FIRST);

    let first = decide(&store, "thread-1", &[no("1", FIRST)]).unwrap();
    let again = decide(&store, "thread-1", &[no("1", FIRST)]).unwrap();

    assert_eq!((first.permits, first.kept), (vec![], vec![]));
    assert_eq!(again.permits, []);
    let known = store.get(asked.id).unwrap();
    assert_eq!(again.kept, [known.outcome.unwrap()]);
    assert_eq!(known.status, ApprovalStatus::Rejected);
}

#[test]
fn test_changed_tool_name_fails_before_authority_is_claimed() {
    let store = ApprovalStore::new();
    let asked = ask(&store, "thread-1", "1", "{}");
    let mut decision = yes("1", "{}");
    decision.name = Some("dangerous_action".into());

    raises(
        decide(&store, "thread-1", &[decision]),
        "tool name does not match",
    );

    assert_eq!(status(&store, asked.id), ApprovalStatus::Pending);
}

#[test]
fn test_identical_cancel_retry_keeps_terminal_cancellation() {
    let store = ApprovalStore::new();
    let asked = ask(&store, "thread-1", "1", "{}");

    let ids = ["approval-1".to_owned()];
    store.decide(&at("thread-1"), &[], &ids).unwrap();
    store.decide(&at("thread-1"), &[], &ids).unwrap();

    assert_eq!(status(&store, asked.id), ApprovalStatus::Cancelled);
}
