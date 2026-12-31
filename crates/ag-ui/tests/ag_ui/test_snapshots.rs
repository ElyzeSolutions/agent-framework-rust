//! The store of conversations.

mod builder;

use agent_framework_ag_ui::{
    AgUiAgent, AgUiOptions, MemorySnapshots, RequestFacts, SnapshotStore, ThreadKey,
    messages_from_json, session_id,
};
use agent_framework_core::types::{ErrorKind, Message};

use crate::support::*;

#[test]
fn test_internal_session_id_is_stable_scoped_and_unambiguous() {
    let raw = "shared-thread";
    let scoped = session_id(Some("tenant-a"), raw);
    assert_eq!(session_id(None, raw), raw);
    assert_eq!(scoped, session_id(Some("tenant-a"), raw));
    let hash = scoped.strip_prefix("ag-ui:v1:scoped:");
    assert_eq!(hash.expect("the prefix").len(), 64);
    assert_ne!(scoped, session_id(Some("tenant-b"), raw));
    assert_ne!(session_id(Some("ab"), "c"), session_id(Some("a"), "bc"));
}

#[test]
fn test_internal_session_id_keeps_scoped_and_unscoped_namespaces_disjoint() {
    let scoped = session_id(Some("tenant-a"), "shared-thread");
    let unscoped = session_id(None, &scoped);
    assert!(unscoped.starts_with("ag-ui:v1:unscoped:"));
    assert_ne!(unscoped, scoped);
    assert_eq!(unscoped, session_id(None, &scoped));
}

#[test]
fn test_thread_snapshot_model_contains_replayable_and_private_snapshot_fields() {
    let empty = serde_json::to_value(snapshot(&json!({}))).unwrap();
    assert_eq!(
        empty,
        json!({"messages": [], "state": null, "interrupt": null, "session_state": null})
    );
}

#[tokio::test]
async fn test_in_memory_snapshot_store_replaces_latest_snapshot() {
    let store = MemorySnapshots::new();
    for (id, count) in [("first", 1), ("second", 2)] {
        let fields = json!({
            "messages": [{"id": id}],
            "state": {"count": count},
            "session_state": {"provider": {"count": count}},
        });
        keep(&store, "tenant-a", "thread-1", &fields).await;
    }
    let found = kept(&store, "tenant-a", "thread-1").await;
    assert_eq!(found["messages"], json!([{"id": "second"}]));
    assert_eq!(found["state"], json!({"count": 2}));
    assert_eq!(found["session_state"], json!({"provider": {"count": 2}}));
}

#[tokio::test]
async fn test_in_memory_snapshot_store_defensively_copies_private_continuation() {
    let store = MemorySnapshots::new();
    let private = json!({"provider": {"count": 1}});
    keep(
        &store,
        "tenant-a",
        "thread-1",
        &json!({"session_state": private}),
    )
    .await;
    let mut read = store
        .load(&thread_key("tenant-a", "thread-1"))
        .await
        .unwrap()
        .unwrap();
    let changed = read.session_state.as_mut().unwrap();
    changed.insert("provider".to_owned(), json!({"count": 3}));
    let again = kept(&store, "tenant-a", "thread-1").await;
    assert_eq!(again["session_state"], private);
}

#[tokio::test]
async fn test_in_memory_snapshot_store_keeps_scopes_separate() {
    let store = MemorySnapshots::new();
    let of = |id: &str| json!([{"id": id, "role": "user", "content": format!("from {id}")}]);
    keep(
        &store,
        "tenant-a",
        "thread-1",
        &json!({"messages": of("a")}),
    )
    .await;
    keep(
        &store,
        "tenant-b",
        "thread-1",
        &json!({"messages": of("b")}),
    )
    .await;
    assert_eq!(
        kept(&store, "tenant-a", "thread-1").await["messages"],
        of("a")
    );
    assert_eq!(
        kept(&store, "tenant-b", "thread-1").await["messages"],
        of("b")
    );
}

#[tokio::test]
async fn test_in_memory_snapshot_store_deletes_and_clears_snapshots() {
    let store = MemorySnapshots::new();
    for (scope, thread, id) in [
        ("tenant-a", "thread-1", "a1"),
        ("tenant-a", "thread-2", "a2"),
        ("tenant-b", "thread-1", "b1"),
    ] {
        let fields = json!({"messages": [{"id": id}], "session_state": {"private": id}});
        keep(&store, scope, thread, &fields).await;
    }
    let first = thread_key("tenant-a", "thread-1");
    assert!(store.delete(&first).await.unwrap());
    assert!(!store.delete(&first).await.unwrap());
    assert!(kept(&store, "tenant-a", "thread-1").await.is_null());
    let second = kept(&store, "tenant-a", "thread-2").await;
    assert_eq!(second["session_state"], json!({"private": "a2"}));

    store.clear(Some("tenant-a")).await.unwrap();
    assert!(kept(&store, "tenant-a", "thread-2").await.is_null());
    let other = kept(&store, "tenant-b", "thread-1").await;
    assert_eq!(other["session_state"], json!({"private": "b1"}));

    store.clear(None).await.unwrap();
    assert!(kept(&store, "tenant-b", "thread-1").await.is_null());
}

#[tokio::test]
async fn test_in_memory_snapshot_store_evicts_oldest_snapshot_when_bounded() {
    let store = MemorySnapshots::with_max(2).unwrap();
    for (thread, id) in [
        ("thread-1", "first"),
        ("thread-2", "second"),
        ("thread-3", "third"),
    ] {
        keep(
            &store,
            "tenant-a",
            thread,
            &json!({"messages": [{"id": id}]}),
        )
        .await;
    }
    assert!(kept(&store, "tenant-a", "thread-1").await.is_null());
    assert!(!kept(&store, "tenant-a", "thread-2").await.is_null());
    assert!(!kept(&store, "tenant-a", "thread-3").await.is_null());
}

/// Python checks a key in each function of the store. Here a wrong key cannot be made.
#[tokio::test]
async fn test_in_memory_snapshot_store_rejects_invalid_keys() {
    for (scope, thread) in [("", "thread-1"), ("tenant-a", ""), ("", "")] {
        let error = ThreadKey::new(scope, thread).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
    }
    let store = MemorySnapshots::new();
    keep(&store, "tenant-a", "thread-1", &json!({"messages": []})).await;
    let error = store.clear(Some("")).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(!kept(&store, "tenant-a", "thread-1").await.is_null());
}

/// A server that comes from an older version can keep its ids of sessions.
#[tokio::test]
async fn test_internal_session_id_supports_deprecated_legacy_mapping() {
    let stub = Stub::new(&json!([]));
    let store = MemorySnapshots::new();
    let options = AgUiOptions::new()
        .snapshots(store)
        .thread_id_as_session_id(true);
    let agent = AgUiAgent::with_options(stub.clone(), options);
    play_as(
        &agent,
        &user_in("shared-thread", "Hi"),
        RequestFacts::scoped("tenant-a"),
    )
    .await;
    let requests = stub.requests();
    assert_eq!(requests[0].session.as_ref().unwrap().id(), "shared-thread");
}
