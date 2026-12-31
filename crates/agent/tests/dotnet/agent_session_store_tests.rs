use agent_framework_agent::{MemorySessionStore, SessionKey, SessionStore as _};
use agent_framework_core::Session;

#[tokio::test]
async fn get_or_create_session_async_stored_session_returns_stored_session_async() {
    let store = MemorySessionStore::new();
    let key = SessionKey::new("conversation-1").unwrap();
    let key = key.with("user", "user-1").unwrap();
    let stored = Session::new();
    store.save(&key, &stored).await.unwrap();
    let session = store.load_or_new(&key).await.unwrap();
    assert_eq!(session.id(), stored.id());
    // The whole key counts: the same conversation of another person is another session.
    let other = SessionKey::new("conversation-1").unwrap();
    let other = other.with("user", "user-2").unwrap();
    let session = store.load_or_new(&other).await.unwrap();
    assert_ne!(session.id(), stored.id());
}

#[tokio::test]
async fn get_or_create_session_async_missing_session_creates_session_async() {
    let store = MemorySessionStore::new();
    let key = SessionKey::new("conversation-1").unwrap();
    let session = store.load_or_new(&key).await.unwrap();
    assert_ne!(session.id(), "conversation-1");
    // Only a save puts it into the store.
    assert!(store.load(&key).await.unwrap().is_none());
}
