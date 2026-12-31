//! The store in memory.

use agent_framework_agent::{MemorySessionStore, SessionKey, SessionStore as _};
use agent_framework_core::Session;

#[tokio::test]
async fn delete_session_async_removes_stored_session_async() {
    let store = MemorySessionStore::new();
    let key = |user: &str| SessionKey::new("s1").unwrap().with("user", user).unwrap();
    for user in ["user-1", "user-2"] {
        store.save(&key(user), &Session::new()).await.unwrap();
    }
    store.delete(&key("user-1")).await.unwrap();
    assert!(store.load(&key("user-1")).await.unwrap().is_none());
    assert!(store.load(&key("user-2")).await.unwrap().is_some());
}

#[tokio::test]
async fn delete_session_async_missing_session_does_not_throw_async() {
    let store = MemorySessionStore::new();
    let missing = SessionKey::new("missing").unwrap();
    store.delete(&missing).await.unwrap();
}
