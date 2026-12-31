//! Stores of conversations.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use agent_framework_ag_ui::{
    MemorySnapshots, SnapshotStore, ThreadKey, ThreadSession, ThreadSnapshot,
};
use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, Result};
use serde_json::Value;

/// A snapshot from the names of Python: `messages`, `state`, `interrupt`, `session_state`.
pub fn snapshot(fields: &Value) -> ThreadSnapshot {
    serde_json::from_value(fields.clone()).expect("a snapshot")
}

pub fn thread_key(scope: &str, thread: &str) -> ThreadKey {
    ThreadKey::new(scope, thread).expect("a key")
}

/// Saves a snapshot.
pub async fn keep(store: &impl SnapshotStore, scope: &str, thread: &str, fields: &Value) {
    let saved = store
        .save(&thread_key(scope, thread), snapshot(fields))
        .await;
    saved.expect("the store must save");
}

/// What the store has, as JSON. `null` when it has nothing.
pub async fn kept(store: &impl SnapshotStore, scope: &str, thread: &str) -> Value {
    let found = store.load(&thread_key(scope, thread)).await;
    let found = found.expect("the store must read");
    serde_json::to_value(found).expect("JSON")
}

/// A store with one snapshot.
pub async fn store_with(scope: &str, thread: &str, fields: &Value) -> Arc<MemorySnapshots> {
    let store = Arc::new(MemorySnapshots::new());
    keep(&*store, scope, thread, fields).await;
    store
}

/// The session of a thread in this store.
pub async fn open_thread(store: &Arc<MemorySnapshots>, scope: &str, thread: &str) -> ThreadSession {
    let store: Arc<dyn SnapshotStore> = Arc::<MemorySnapshots>::clone(store);
    let session = ThreadSession::open(Some(store), Some(scope), thread).await;
    session.expect("the thread must open")
}

type Seen = dyn Fn(&ThreadSnapshot) + Send + Sync;

/// A store that shows each snapshot to a test before it keeps it, and counts them.
#[derive(Clone)]
pub struct SeenStore {
    store: Arc<MemorySnapshots>,
    saves: Arc<AtomicUsize>,
    see: Arc<Seen>,
}

impl SeenStore {
    pub fn new(see: impl Fn(&ThreadSnapshot) + Send + Sync + 'static) -> Self {
        Self {
            store: Arc::default(),
            saves: Arc::default(),
            see: Arc::new(see),
        }
    }

    pub fn saves(&self) -> usize {
        self.saves.load(Ordering::SeqCst)
    }
}

impl SnapshotStore for SeenStore {
    fn save<'a>(
        &'a self,
        key: &'a ThreadKey,
        snapshot: ThreadSnapshot,
    ) -> BoxFuture<'a, Result<()>> {
        self.saves.fetch_add(1, Ordering::SeqCst);
        (self.see)(&snapshot);
        self.store.save(key, snapshot)
    }

    fn load<'a>(&'a self, key: &'a ThreadKey) -> BoxFuture<'a, Result<Option<ThreadSnapshot>>> {
        self.store.load(key)
    }

    fn delete<'a>(&'a self, key: &'a ThreadKey) -> BoxFuture<'a, Result<bool>> {
        self.store.delete(key)
    }

    fn clear<'a>(&'a self, scope: Option<&'a str>) -> BoxFuture<'a, Result<()>> {
        self.store.clear(scope)
    }
}

/// `_FailNextSaveStore`: a store that can fail one time and keeps what it had.
#[derive(Clone, Default)]
pub struct FailNext {
    pub store: Arc<MemorySnapshots>,
    is_broken: Arc<AtomicBool>,
}

impl FailNext {
    pub fn fail_next_save(&self) {
        self.is_broken.store(true, Ordering::SeqCst);
    }
}

impl SnapshotStore for FailNext {
    fn save<'a>(
        &'a self,
        key: &'a ThreadKey,
        snapshot: ThreadSnapshot,
    ) -> BoxFuture<'a, Result<()>> {
        if self.is_broken.swap(false, Ordering::SeqCst) {
            return Box::pin(async { Err(Error::new(ErrorKind::Storage, "store down")) });
        }
        self.store.save(key, snapshot)
    }

    fn load<'a>(&'a self, key: &'a ThreadKey) -> BoxFuture<'a, Result<Option<ThreadSnapshot>>> {
        self.store.load(key)
    }

    fn delete<'a>(&'a self, key: &'a ThreadKey) -> BoxFuture<'a, Result<bool>> {
        self.store.delete(key)
    }

    fn clear<'a>(&'a self, scope: Option<&'a str>) -> BoxFuture<'a, Result<()>> {
        self.store.clear(scope)
    }
}

/// A store that reads nothing and cannot write.
#[derive(Debug)]
pub struct FailingStore;

impl SnapshotStore for FailingStore {
    fn save<'a>(&'a self, _: &'a ThreadKey, _: ThreadSnapshot) -> BoxFuture<'a, Result<()>> {
        Box::pin(async { Err(Error::new(ErrorKind::Other, "storage down")) })
    }

    fn load<'a>(&'a self, _: &'a ThreadKey) -> BoxFuture<'a, Result<Option<ThreadSnapshot>>> {
        Box::pin(async { Ok(None) })
    }

    fn delete<'a>(&'a self, _: &'a ThreadKey) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async { Ok(false) })
    }

    fn clear<'a>(&'a self, _: Option<&'a str>) -> BoxFuture<'a, Result<()>> {
        Box::pin(async { Ok(()) })
    }
}
