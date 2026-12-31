//! Locks with a key, and work that blocks a thread.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use agent_framework_core::types::{Error, ErrorKind, Result};
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard};
use tokio::task::JoinError;
use tracing::instrument::WithSubscriber;
use tracing::{Instrument, Span, dispatcher};

/// One lock for each key. A lock goes away when nobody uses it.
pub(crate) struct Locks<K>(Mutex<BTreeMap<K, Weak<AsyncMutex<()>>>>);

/// The right to work on a key. It ends when it is dropped.
pub(crate) type Held = OwnedMutexGuard<()>;

impl<K: Ord> Locks<K> {
    pub(crate) const fn new() -> Self {
        Self(Mutex::new(BTreeMap::new()))
    }

    /// Waits until nobody else works on the key. Tasks go in the order in which they came.
    pub(crate) async fn hold(&self, key: K) -> Held {
        self.lock_of(key).lock_owned().await
    }

    fn lock_of(&self, key: K) -> Arc<AsyncMutex<()>> {
        let mut locks = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(lock) = locks.get(&key).and_then(Weak::upgrade) {
            return lock;
        }
        // Only locks in use stay, so this is short, and the map does not grow with the number of sessions.
        locks.retain(|_, lock| lock.strong_count() > 0);
        let lock = Arc::new(AsyncMutex::new(()));
        locks.insert(key, Arc::downgrade(&lock));
        lock
    }
}

/// Runs work that blocks, away from the async threads. The work ends also when somebody drops the future.
pub(crate) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T> {
    // The log lines of the work belong to the caller, not to the thread.
    let span = Span::current();
    let logger = dispatcher::get_default(Clone::clone);
    let work = move || dispatcher::with_default(&logger, || span.in_scope(work));
    tokio::task::spawn_blocking(work).await.map_err(unfinished)
}

/// Runs work that ends also when somebody drops the future.
pub(crate) async fn to_end<T: Send + 'static>(
    work: impl Future<Output = T> + Send + 'static,
) -> Result<T> {
    let work = work.in_current_span().with_current_subscriber();
    tokio::spawn(work).await.map_err(unfinished)
}

fn unfinished(error: JoinError) -> Error {
    Error::new(ErrorKind::Storage, "The work on a file did not end.").with_source(error)
}
