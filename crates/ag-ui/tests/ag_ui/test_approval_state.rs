//! `test_approval_state.py`: the store, and its keys.

use std::sync::Barrier;

use agent_framework_ag_ui::{ApprovalError, ApprovalOwner, ApprovalStore, ApprovalThread};

use crate::support::*;

#[test]
fn test_approval_state_thread_id_allows_unscoped_thread() {
    let thread = ApprovalThread::new(None, "thread-1").unwrap();
    assert_eq!(thread.scope(), None);
}

#[test]
fn test_approval_state_thread_id_scopes_thread() {
    let thread = ApprovalThread::new(Some("tenant-a"), "thread-1").unwrap();
    assert_ne!(thread, ApprovalThread::new(None, "thread-1").unwrap());
    assert_eq!(thread.scope(), Some("tenant-a"));
}

#[test]
fn test_approval_state_thread_id_is_injective_across_separator_like_values() {
    let one = ApprovalThread::new(Some("tenant"), "one\u{1f}two").unwrap();
    let two = ApprovalThread::new(Some("tenant\u{1f}one"), "two").unwrap();
    assert_ne!(one, two);
}

#[test]
fn test_approval_state_thread_id_separates_scoped_and_unscoped_namespaces() {
    let store = ApprovalStore::new();
    ask(&store, "tenant/foo", "1", "{}");
    for thread in ["foo", "tenant", "s:6:tenant:3:foo"] {
        let unscoped = ApprovalThread::new(None, thread).unwrap();
        assert_eq!(store.find(&unscoped, "approval-1"), None);
    }
}

#[test]
fn test_approval_state_thread_id_rejects_invalid_scope() {
    raises(
        ApprovalThread::new(Some(""), "thread-1"),
        "scope must be a non-empty string",
    );
}

#[test]
fn test_approval_state_thread_id_rejects_invalid_thread_id() {
    raises(
        ApprovalThread::new(None, ""),
        "thread_id must be a non-empty string",
    );
}

#[test]
fn test_approval_state_store_rejects_invalid_max_entries() {
    raises(
        ApprovalStore::new().max_entries(0),
        "max_entries must be greater than 0",
    );
}

#[test]
fn test_approval_state_store_registers_explicit_execution_owner() {
    let store = ApprovalStore::new();
    let mut asked = question("thread-1", "1", "{}");
    asked.owner = ApprovalOwner::Deferred;
    asked.threads.push(at("provider-thread-1"));
    asked.aliases = vec!["request-1".into()];
    store.ask(asked).unwrap();

    let known = store.find_open(&at("thread-1"), "approval-1").unwrap();
    assert_eq!(known.question.owner, ApprovalOwner::Deferred);
    let other = store.find_open(&at("provider-thread-1"), "request-1");
    assert_eq!(other, Some(known));
}

#[test]
fn test_approval_state_store_does_not_evict_active_entries() {
    let store = ApprovalStore::new().max_entries(1).unwrap();
    ask(&store, "thread-1", "1", "{}");

    let second = store.ask(question("thread-2", "2", "{}"));

    assert_eq!(second, Err(ApprovalError::Full));
    assert_eq!(store.waiting(&at("thread-1"), false), ["approval-1"]);
}

#[test]
fn test_approval_state_store_does_not_evict_active_middleware_state() {
    let store = ApprovalStore::new().max_entries(1).unwrap();
    let first = object(&json!({"call_id": "call-1"}));
    store.save_session(&at("thread-1"), first.clone()).unwrap();

    let second = object(&json!({"call_id": "call-2"}));
    let second = store.save_session(&at("thread-2"), second);

    assert_eq!(second, Err(ApprovalError::Full));
    assert_eq!(store.session(&at("thread-1")), Some(first));
    assert_eq!(store.session(&at("thread-2")), None);
}

#[test]
fn test_approval_state_store_enforces_capacity_across_concurrent_first_writes() {
    let store = ApprovalStore::new().max_entries(1).unwrap();
    let start = Barrier::new(2);
    let write = |thread: &str| {
        let state = object(&json!({"call_id": thread}));
        start.wait();
        store.save_session(&at(thread), state)
    };

    let (one, two) = std::thread::scope(|threads| {
        let one = threads.spawn(|| write("thread-1"));
        let two = threads.spawn(|| write("thread-2"));
        (one.join().unwrap(), two.join().unwrap())
    });

    assert_ne!(one.is_ok(), two.is_ok());
    let kept = ["thread-1", "thread-2"].map(|thread| store.session(&at(thread)).is_some());
    assert_eq!(kept, [one.is_ok(), two.is_ok()]);
}
