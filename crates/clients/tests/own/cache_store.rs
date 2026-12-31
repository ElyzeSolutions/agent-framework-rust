//! The store in memory.

use agent_framework_clients::MemoryStore;
use agent_framework_core::CacheStore as _;
use agent_framework_testkit::in_time;

async fn has(store: &MemoryStore, key: &str) -> bool {
    in_time(store.get(key)).await.unwrap().is_some()
}

async fn set(store: &MemoryStore, key: &str, bytes: usize) {
    in_time(store.set(key, vec![0; bytes])).await.unwrap();
}

#[tokio::test]
async fn the_entry_that_nobody_used_goes_first() {
    let store = MemoryStore::new(30);
    for key in ["a", "b", "c"] {
        set(&store, key, 10).await;
    }
    assert!(has(&store, "a").await);
    set(&store, "d", 10).await;
    assert!(!has(&store, "b").await);
    assert!(has(&store, "a").await);
    assert!(has(&store, "c").await);
    assert!(has(&store, "d").await);
}

#[tokio::test]
async fn a_value_that_is_too_big_pushes_nothing_out() {
    let store = MemoryStore::new(30);
    set(&store, "a", 10).await;
    set(&store, "b", 10).await;
    set(&store, "b", 31).await;
    assert!(has(&store, "a").await);
    // The old value is not true any more.
    assert!(!has(&store, "b").await);
    assert_eq!(store.len(), 1);
}

#[tokio::test]
async fn a_new_value_takes_the_room_of_the_old_one() {
    let store = MemoryStore::new(30);
    for _ in 0..10 {
        set(&store, "a", 20).await;
    }
    set(&store, "b", 10).await;
    assert_eq!(store.len(), 2);
    store.clear();
    assert!(store.is_empty());
    set(&store, "a", 30).await;
    assert_eq!(store.len(), 1);
}
