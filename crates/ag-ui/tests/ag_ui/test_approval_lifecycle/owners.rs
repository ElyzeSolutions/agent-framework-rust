//! Who runs a call.

use agent_framework_ag_ui::{ApprovalError, ApprovalOwner, ApprovalStatus, ApprovalStore};
use agent_framework_core::types::Content;

use crate::support::*;

#[test]
fn test_hosted_approval_is_forwarded_only_by_its_owner_and_settles_same_occurrence() {
    let store = ApprovalStore::new();
    let arguments = r#"{"query":"azure"}"#;
    let mut asked = question("thread-1", "1", arguments);
    asked.owner = ApprovalOwner::Hosted;
    let asked = store.ask(asked).unwrap();
    let permit = claim(&store, "thread-1", yes("1", arguments));

    let local = store.begin(&permit, ApprovalOwner::Local);
    raises(local, "hosted");
    assert_eq!(status(&store, asked.id), ApprovalStatus::Claimed);

    store.begin(&permit, ApprovalOwner::Hosted).unwrap();
    assert_eq!(status(&store, asked.id), ApprovalStatus::Executing);
    let result = Content::function_result("call-1", "hosted");
    let outcome = store.settle(&permit, vec![result.clone()]).unwrap();

    assert_eq!(permit.owner, ApprovalOwner::Hosted);
    assert_eq!(outcome.approval, asked.id);
    assert_eq!(outcome.contents, std::slice::from_ref(&result));
    assert_eq!(outcome.results, [result]);
    assert_eq!(outcome.question.status, Some(ApprovalStatus::Settled));
    assert!(outcome.question.is_over());
    assert_eq!(status(&store, asked.id), ApprovalStatus::Settled);
}

#[test]
fn test_execution_failure_becomes_indeterminate_and_keeps_unexecuted_sibling_claimed() {
    let store = ApprovalStore::new();
    let (first, second) = (r#"{"value":"first"}"#, r#"{"value":"second"}"#);
    let one = ask(&store, "thread-1", "1", first);
    let two = ask(&store, "thread-1", "2", second);
    let decided = decide(&store, "thread-1", &[yes("1", first), yes("2", second)]).unwrap();

    let mut starts = 0;
    let failed = execute(&store, &decided.permits[0], || {
        starts += 1;
        None
    });
    assert_eq!(failed, Ok(None));
    assert_eq!(starts, 1);
    assert_eq!(status(&store, one.id), ApprovalStatus::Indeterminate);
    assert_eq!(status(&store, two.id), ApprovalStatus::Claimed);

    let again = decide(&store, "thread-1", &[yes("1", first)]).unwrap_err();
    assert_eq!(again, ApprovalError::Uncertain);
    let text = "Approval execution outcome is indeterminate; automatic retry is unsafe.";
    assert_eq!(again.to_string(), text);

    done(&store, &decided.permits[1], "call-2", "wrote second");
    assert_eq!(status(&store, two.id), ApprovalStatus::Settled);
}

/// The first try is gone. The second one works, because the call has a key.
fn retries(owner: ApprovalOwner) {
    let store = ApprovalStore::new();
    let mut asked = question("thread-1", "1", "{}");
    asked.owner = owner;
    asked.retry_key = Some("operation-1".into());
    let asked = store.ask(asked).unwrap();
    let permit = claim(&store, "thread-1", yes("1", "{}"));

    assert_eq!(execute(&store, &permit, || None), Ok(None));
    assert_eq!(status(&store, asked.id), ApprovalStatus::Claimed);
    let outcome = done(&store, &permit, "call-1", "recorded");

    assert_eq!(status(&store, asked.id), ApprovalStatus::Settled);
    assert_eq!(
        outcome.results,
        [Content::function_result("call-1", "recorded")]
    );
}

#[test]
fn test_explicit_idempotency_key_allows_retry_after_execution_interruption() {
    retries(ApprovalOwner::Local);
}

#[test]
fn test_hosted_idempotency_key_allows_retry_after_forwarding_interruption() {
    retries(ApprovalOwner::Hosted);
}

#[test]
fn test_accepted_declaration_without_execution_owner_remains_pending() {
    let store = ApprovalStore::new();
    let mut asked = question("thread-1", "1", "{}");
    asked.owner = ApprovalOwner::Unavailable;
    let asked = store.ask(asked).unwrap();

    let decided = decide(&store, "thread-1", &[yes("1", "{}")]).unwrap();

    assert_eq!(decided.permits, []);
    assert_eq!(status(&store, asked.id), ApprovalStatus::Pending);
}
