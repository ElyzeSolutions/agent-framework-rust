//! `DelegatingAgentSessionStoreTests`: a store around another store.

use std::sync::{Arc, Mutex};

use agent_framework_agent::{MemorySessionStore, SessionKey, SessionStore};
use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, Session};
use agent_framework_testkit::in_time;
use futures_util::future::poll_immediate;
use tokio::sync::Semaphore;

fn key() -> SessionKey {
    let key = SessionKey::new("test-conversation-id").unwrap();
    key.with("user", "test-user-id").unwrap()
}

/// The inner store. It writes down each call, and it can wait.
struct Inner {
    store: MemorySessionStore,
    calls: Mutex<Vec<(&'static str, SessionKey)>>,
    gate: Semaphore,
}

impl Inner {
    fn new(is_open: bool) -> Arc<Self> {
        Arc::new(Self {
            store: MemorySessionStore::new(),
            calls: Mutex::default(),
            gate: Semaphore::new(if is_open { 100 } else { 0 }),
        })
    }

    async fn enter(&self, name: &'static str, key: &SessionKey) {
        self.calls.lock().unwrap().push((name, key.clone()));
        self.gate.acquire().await.unwrap().forget();
    }

    fn calls(&self) -> Vec<(&'static str, SessionKey)> {
        self.calls.lock().unwrap().clone()
    }
}

impl SessionStore for Inner {
    fn load<'a>(&'a self, key: &'a SessionKey) -> BoxFuture<'a, Result<Option<Session>>> {
        Box::pin(async move {
            self.enter("load", key).await;
            self.store.load(key).await
        })
    }

    fn save<'a>(&'a self, key: &'a SessionKey, session: &'a Session) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            self.enter("save", key).await;
            self.store.save(key, session).await
        })
    }

    fn delete<'a>(&'a self, key: &'a SessionKey) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            self.enter("delete", key).await;
            self.store.delete(key).await
        })
    }

    fn load_or_new<'a>(&'a self, key: &'a SessionKey) -> BoxFuture<'a, Result<Session>> {
        Box::pin(async move {
            self.enter("load_or_new", key).await;
            self.store.load_or_new(key).await
        })
    }
}

/// A shared store as a program holds it.
fn delegating(inner: &Arc<Inner>) -> Arc<dyn SessionStore> {
    // Two layers, so that the calls go through the store for `Arc`.
    Arc::new(Arc::clone(inner))
}

#[tokio::test]
async fn get_session_async_delegates_to_inner_store_async() {
    let inner = Inner::new(true);
    let session = Session::with_id("s-1");
    inner.store.save(&key(), &session).await.unwrap();
    let loaded = delegating(&inner).load(&key()).await.unwrap();
    assert_eq!(loaded.unwrap().id(), "s-1");
    assert_eq!(inner.calls(), [("load", key())]);
}

#[tokio::test]
async fn save_session_async_delegates_to_inner_store_async() {
    let inner = Inner::new(true);
    let session = Session::with_id("s-1");
    delegating(&inner).save(&key(), &session).await.unwrap();
    assert_eq!(inner.calls(), [("save", key())]);
    let saved = inner.store.load(&key()).await.unwrap();
    assert_eq!(saved.unwrap().id(), "s-1");
}

#[tokio::test]
async fn delete_session_async_delegates_to_inner_store_async() {
    let inner = Inner::new(true);
    inner.store.save(&key(), &Session::new()).await.unwrap();
    delegating(&inner).delete(&key()).await.unwrap();
    assert_eq!(inner.calls(), [("delete", key())]);
    assert!(inner.store.load(&key()).await.unwrap().is_none());
}

#[tokio::test]
async fn get_session_async_awaits_inner_store_result_async() {
    let inner = Inner::new(false);
    let session = Session::with_id("s-1");
    inner.store.save(&key(), &session).await.unwrap();
    let (store, key) = (delegating(&inner), key());
    let mut load = store.load(&key);
    assert!(poll_immediate(&mut load).await.is_none());
    inner.gate.add_permits(1);
    assert_eq!(in_time(load).await.unwrap().unwrap().id(), "s-1");
}

#[tokio::test]
async fn save_session_async_awaits_inner_store_completion_async() {
    let inner = Inner::new(false);
    let (store, key, session) = (delegating(&inner), key(), Session::new());
    let mut save = store.save(&key, &session);
    assert!(poll_immediate(&mut save).await.is_none());
    assert!(inner.store.load(&key).await.unwrap().is_none());
    inner.gate.add_permits(1);
    in_time(save).await.unwrap();
    assert!(inner.store.load(&key).await.unwrap().is_some());
}

/// Changes only how a session is read.
struct OwnLoad(Arc<Inner>);

impl SessionStore for OwnLoad {
    fn load<'a>(&'a self, _: &'a SessionKey) -> BoxFuture<'a, Result<Option<Session>>> {
        Box::pin(std::future::ready(Ok(Some(Session::with_id("own")))))
    }

    fn save<'a>(&'a self, key: &'a SessionKey, session: &'a Session) -> BoxFuture<'a, Result<()>> {
        self.0.save(key, session)
    }

    fn delete<'a>(&'a self, key: &'a SessionKey) -> BoxFuture<'a, Result<()>> {
        self.0.delete(key)
    }
}

#[tokio::test]
async fn get_or_create_session_async_uses_overridden_get_session_async_async() {
    let inner = Inner::new(true);
    let store: Arc<dyn SessionStore> = Arc::new(OwnLoad(Arc::clone(&inner)));
    let session = store.load_or_new(&key()).await.unwrap();
    assert_eq!(session.id(), "own");
    assert_eq!(inner.calls(), []);
}
