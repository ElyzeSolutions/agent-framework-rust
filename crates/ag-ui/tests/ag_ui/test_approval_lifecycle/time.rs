//! Limits of time and number.

use agent_framework_ag_ui::{ApprovalError, ApprovalStatus, ApprovalStore};

use crate::support::*;

#[test]
fn test_active_occurrence_is_not_evicted_when_capacity_is_exhausted() {
    let store = ApprovalStore::new().max_entries(1).unwrap();
    let asked = ask(&store, "thread-1", "1", r#"{"secret":"first"}"#);

    let second = store.ask(question("thread-2", "2", r#"{"secret":"second"}"#));

    assert_eq!(second, Err(ApprovalError::Full));
    assert_eq!(status(&store, asked.id), ApprovalStatus::Pending);
}

#[test]
fn test_abandoned_pending_occurrence_expires_and_releases_capacity() {
    let store = ApprovalStore::new().max_entries(1).unwrap();
    let store = store
        .pending_for(secs(20))
        .unwrap()
        .finished_for(secs(10))
        .unwrap();
    let (store, clock) = with_clock(store);
    let abandoned = ask(&store, "thread-abandoned", "abandoned", "{}");

    clock.advance(secs(31));
    let next = ask(&store, "thread-replacement", "replacement", "{}");

    assert_eq!(next.status, ApprovalStatus::Pending);
    assert_eq!(store.get(abandoned.id), None);
    let late = decide(&store, "thread-abandoned", &[yes("abandoned", "{}")]);
    assert_eq!(late, Err(ApprovalError::Missing));
}

#[test]
fn test_safe_claim_release_restarts_pending_retention_window() {
    let store = ApprovalStore::new().pending_for(secs(20)).unwrap();
    let (store, clock) = with_clock(store);
    let asked = ask(&store, "thread-1", "1", "{}");
    let permit = claim(&store, "thread-1", yes("1", "{}"));

    clock.advance(secs(19));
    store.release(&permit, true).unwrap();
    clock.advance(secs(2));

    let open = store.find_open(&at("thread-1"), "approval-1").unwrap();
    assert_eq!(open.id, asked.id);
}

#[test]
fn test_claim_release_can_preserve_original_pending_retention_window() {
    let store = ApprovalStore::new().pending_for(secs(20)).unwrap();
    let (store, clock) = with_clock(store);
    let asked = ask(&store, "thread-1", "1", "{}");
    let permit = claim(&store, "thread-1", yes("1", "{}"));

    clock.advance(secs(19));
    store.release(&permit, false).unwrap();
    clock.advance(secs(2));

    assert_eq!(store.find_open(&at("thread-1"), "approval-1"), None);
    assert_eq!(status(&store, asked.id), ApprovalStatus::Expired);
}

#[test]
fn test_capacity_is_enforced_per_trusted_scope() {
    let store = ApprovalStore::new().max_entries(1).unwrap();
    ask(&store, "tenant-a/thread-1", "a-1", "{}");

    let second = store.ask(question("tenant-a/thread-2", "a-2", "{}"));
    let other = ask(&store, "tenant-b/thread-1", "b-1", "{}");

    assert_eq!(second, Err(ApprovalError::Full));
    assert_eq!(other.status, ApprovalStatus::Pending);
}

#[test]
fn test_terminal_outcome_expires_only_after_configured_retention_window() {
    let store = ApprovalStore::new().max_entries(1).unwrap();
    let (store, clock) = with_clock(store.finished_for(secs(30)).unwrap());
    let asked = ask(&store, "thread-1", "1", "{}");
    let permit = claim(&store, "thread-1", yes("1", "{}"));
    let outcome = done(&store, &permit, "call-1", "done");

    clock.advance(secs(29));
    let again = decide(&store, "thread-1", &[yes("1", "{}")]).unwrap();
    assert_eq!(again.kept, [outcome]);

    clock.advance(secs(2));
    let next = ask(&store, "thread-2", "2", "{}");
    assert_eq!(next.status, ApprovalStatus::Pending);
    let late = decide(&store, "thread-1", &[yes("1", "{}")]);
    assert_eq!(late, Err(ApprovalError::Missing));
    assert_eq!(store.get(asked.id), None);
}

#[test]
fn test_indeterminate_occurrence_remains_protected_after_terminal_retention_window() {
    let store = ApprovalStore::new().max_entries(1).unwrap();
    let (store, clock) = with_clock(store.finished_for(secs(30)).unwrap());
    let asked = ask(&store, "thread-1", "1", "{}");
    let permit = claim(&store, "thread-1", yes("1", "{}"));
    assert_eq!(execute(&store, &permit, || None), Ok(None));

    clock.advance(secs(900));

    let second = store.ask(question("thread-2", "2", "{}"));
    assert_eq!(second, Err(ApprovalError::Full));
    assert_eq!(status(&store, asked.id), ApprovalStatus::Indeterminate);
}

#[test]
fn test_indeterminate_occurrence_is_reclaimed_after_its_safety_window() {
    let store = ApprovalStore::new().max_entries(1).unwrap();
    let store = store
        .uncertain_for(secs(30))
        .unwrap()
        .finished_for(secs(10))
        .unwrap();
    let (store, clock) = with_clock(store);
    let uncertain = ask(&store, "tenant-a/thread-1", "uncertain", "{}");
    let permit = claim(&store, "tenant-a/thread-1", yes("uncertain", "{}"));
    assert_eq!(execute(&store, &permit, || None), Ok(None));

    clock.advance(secs(29));
    let blocked = store.ask(question("tenant-a/thread-2", "blocked", "{}"));
    assert_eq!(blocked, Err(ApprovalError::Full));

    clock.advance(secs(2));
    let next = ask(&store, "tenant-a/thread-2", "replacement", "{}");
    assert_eq!(next.status, ApprovalStatus::Pending);
    assert_eq!(store.get(uncertain.id), None);
    let late = decide(&store, "tenant-a/thread-1", &[yes("uncertain", "{}")]);
    assert_eq!(late, Err(ApprovalError::Missing));
}

#[test]
fn test_expired_authority_cannot_be_claimed() {
    let store = ApprovalStore::new();
    let asked = ask(&store, "thread-1", "1", "{}");

    store
        .expire(&at("thread-1"), &["approval-1".to_owned()])
        .unwrap();

    let late = decide(&store, "thread-1", &[yes("1", "{}")]);
    raises(late, "expired");
    assert_eq!(status(&store, asked.id), ApprovalStatus::Expired);
}

#[test]
fn test_terminal_purge_cannot_mutate_indexes_during_thread_snapshot_read() {
    // One lock guards everything, so a read never sees half of a purge. Many reads run while the purge comes.
    let (store, clock) = with_clock(ApprovalStore::new().finished_for(secs(1)).unwrap());
    let ended = ask(&store, "terminal-thread", "terminal", "{}");
    let cancelled = ["approval-terminal".to_owned()];
    store
        .decide(&at("terminal-thread"), &[], &cancelled)
        .unwrap();
    let pending = ask(&store, "pending-thread", "pending", "{}");

    std::thread::scope(|threads| {
        for _ in 0..4 {
            threads.spawn(|| {
                for _ in 0..500 {
                    assert_eq!(store.of_thread(&at("unrelated-thread")), []);
                    let open = store.of_thread(&at("pending-thread"));
                    assert_eq!(open, std::slice::from_ref(&pending));
                }
            });
        }
        threads.spawn(|| {
            clock.advance(secs(2));
            ask(&store, "new-thread", "new", "{}");
        });
    });

    assert_eq!(store.get(ended.id), None);
}
