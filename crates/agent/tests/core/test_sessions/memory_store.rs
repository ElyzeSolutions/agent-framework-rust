//! Sessions in this process.

use agent_framework_agent::{MemorySessionStore, SessionKey, SessionStore};
use agent_framework_core::Session;
use agent_framework_core::types::ErrorKind;
use serde_json::{Value, json};

mod test_session_store {
    use super::*;

    fn key() -> SessionKey {
        SessionKey::new("session-1").unwrap()
    }

    fn values(session: &Session) -> Value {
        session.get::<Value>("nested").unwrap().unwrap()["values"].clone()
    }

    fn with_values() -> Session {
        let session = Session::with_id("session-1");
        session.set("nested", json!({"values": ["original"]}));
        session
    }

    fn change(session: &Session) {
        let add = |nested: &mut Value| nested["values"] = json!(["original", "changed"]);
        session.update("nested", add).unwrap();
        assert_eq!(values(session), json!(["original", "changed"]));
    }

    async fn stored(store: &MemorySessionStore) -> Session {
        store.load(&key()).await.unwrap().unwrap()
    }

    #[tokio::test]
    async fn test_get_returns_none_for_missing_id() {
        let store = MemorySessionStore::new();
        assert!(store.load(&key()).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn test_set_then_get_returns_independent_copy() {
        let store = MemorySessionStore::new();
        store.save(&key(), &with_values()).await.unwrap();
        change(&stored(&store).await);
        assert_eq!(values(&stored(&store).await), json!(["original"]));
    }

    #[tokio::test]
    async fn test_set_stores_independent_snapshot() {
        let store = MemorySessionStore::new();
        let session = with_values();
        store.save(&key(), &session).await.unwrap();
        change(&session);
        assert_eq!(values(&stored(&store).await), json!(["original"]));
    }

    #[tokio::test]
    async fn test_set_replaces_existing_entry() {
        let store = MemorySessionStore::new();
        for id in ["first", "second"] {
            store.save(&key(), &Session::with_id(id)).await.unwrap();
        }
        assert_eq!(stored(&store).await.id(), "second");
    }

    #[tokio::test]
    async fn test_delete_forgets_session() {
        let store = MemorySessionStore::new();
        store.save(&key(), &Session::new()).await.unwrap();
        store.delete(&key()).await.unwrap();
        assert!(store.load(&key()).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn test_accepts_opaque_non_empty_session_id() {
        for id in ["two words", "tenant/user", "session.id", "caf\u{e9}"] {
            let store = MemorySessionStore::new();
            let key = SessionKey::new(id).unwrap();
            store.save(&key, &Session::new()).await.unwrap();
            assert!(store.load(&key).await.unwrap().is_some(), "{id}");
            store.delete(&key).await.unwrap();
            assert!(store.load(&key).await.unwrap().is_none(), "{id}");
        }
    }

    #[test]
    fn test_empty_session_id_raises() {
        // Each function of a store takes a key, and there is no key with an empty id.
        let error = SessionKey::new("").unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(error.to_string().contains("session_id"), "{error}");
    }
}
