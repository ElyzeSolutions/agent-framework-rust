//! The last state of each conversation.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::{Mutex, MutexGuard, PoisonError};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use serde::{Deserialize, Serialize};

use super::ThreadKey;

/// What a screen needs to show a conversation again, and what the agent needs to go on.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThreadSnapshot {
    /// The messages.
    pub messages: Vec<JsonMap>,
    /// The state that the agent and the screen share.
    pub state: Option<JsonMap>,
    /// The questions that wait for a person.
    pub interrupt: Option<Vec<JsonMap>>,
    /// The state of the session of the agent. It is for the server only, and never goes to a client.
    pub session_state: Option<JsonMap>,
}

/// Shows sizes only. A log must not have the words of a person.
impl fmt::Debug for ThreadSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ThreadSnapshot")
            .field("messages", &self.messages.len())
            .field("state", &self.state.as_ref().map(JsonMap::len))
            .field("interrupt", &self.interrupt.as_ref().map(Vec::len))
            .field("has_session_state", &self.session_state.is_some())
            .finish()
    }
}

/// Keeps the last [`ThreadSnapshot`] of each thread.
///
/// The key has the scope and the id of the thread. A store must use both: the id alone comes from the client.
pub trait SnapshotStore: Send + Sync {
    /// Keeps this snapshot in the place of the last one.
    fn save<'a>(
        &'a self,
        key: &'a ThreadKey,
        snapshot: ThreadSnapshot,
    ) -> BoxFuture<'a, Result<()>>;

    /// The last snapshot.
    fn load<'a>(&'a self, key: &'a ThreadKey) -> BoxFuture<'a, Result<Option<ThreadSnapshot>>>;

    /// Removes a thread. True when there was one.
    fn delete<'a>(&'a self, key: &'a ThreadKey) -> BoxFuture<'a, Result<bool>>;

    /// Removes all threads of a scope, or all threads.
    fn clear<'a>(&'a self, scope: Option<&'a str>) -> BoxFuture<'a, Result<()>>;
}

#[deny(clippy::missing_trait_methods)]
impl<S: SnapshotStore + ?Sized> SnapshotStore for std::sync::Arc<S> {
    fn save<'a>(
        &'a self,
        key: &'a ThreadKey,
        snapshot: ThreadSnapshot,
    ) -> BoxFuture<'a, Result<()>> {
        (**self).save(key, snapshot)
    }

    fn load<'a>(&'a self, key: &'a ThreadKey) -> BoxFuture<'a, Result<Option<ThreadSnapshot>>> {
        (**self).load(key)
    }

    fn delete<'a>(&'a self, key: &'a ThreadKey) -> BoxFuture<'a, Result<bool>> {
        (**self).delete(key)
    }

    fn clear<'a>(&'a self, scope: Option<&'a str>) -> BoxFuture<'a, Result<()>> {
        (**self).clear(scope)
    }
}

/// Keeps snapshots in the memory of this process. It is for a test and for one machine: a restart loses all.
///
/// When it is full, the scope with the most threads loses the one that was saved the longest time ago. So a person with many threads
/// pushes out own ones, and not the one of another person.
pub struct MemorySnapshots {
    max: usize,
    kept: Mutex<Kept>,
}

#[derive(Default)]
struct Kept {
    snapshots: HashMap<ThreadKey, (u64, ThreadSnapshot)>,
    /// The keys of each scope in the order of the last save. No scope is empty.
    scopes: HashMap<String, BTreeMap<u64, ThreadKey>>,
    next: u64,
}

impl MemorySnapshots {
    /// How many threads are kept without another number.
    pub const DEFAULT_MAX: usize = 1_000;

    /// A store for [`DEFAULT_MAX`](Self::DEFAULT_MAX) threads.
    #[must_use]
    pub fn new() -> Self {
        Self {
            max: Self::DEFAULT_MAX,
            kept: Mutex::default(),
        }
    }

    /// A store for this number of threads of all scopes together.
    ///
    /// # Errors
    ///
    /// The number is 0.
    pub fn with_max(max: usize) -> Result<Self> {
        if max == 0 {
            let text = "max_snapshots must be greater than 0.";
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        Ok(Self { max, ..Self::new() })
    }

    fn lock(&self) -> MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Default for MemorySnapshots {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for MemorySnapshots {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MemorySnapshots")
            .field("max", &self.max)
            .field("threads", &self.lock().snapshots.len())
            .finish_non_exhaustive()
    }
}

impl Kept {
    fn remove(&mut self, key: &ThreadKey) -> bool {
        let old = self.snapshots.remove(key);
        if let Some((place, _)) = &old
            && let Some(own) = self.scopes.get_mut(key.scope())
        {
            own.remove(place);
            if own.is_empty() {
                self.scopes.remove(key.scope());
            }
        }
        old.is_some()
    }

    /// The thread that goes when the store is full: the oldest one of the scope with the most threads.
    fn oldest_of_the_largest(&self) -> Option<ThreadKey> {
        let first = |own: &BTreeMap<u64, ThreadKey>| Some(*own.first_key_value()?.0);
        let largest = self
            .scopes
            .values()
            .max_by_key(|own| (own.len(), Reverse(first(own))))?;
        largest.first_key_value().map(|(_, key)| key.clone())
    }
}

impl SnapshotStore for MemorySnapshots {
    fn save<'a>(
        &'a self,
        key: &'a ThreadKey,
        snapshot: ThreadSnapshot,
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let mut kept = self.lock();
            kept.remove(key);
            let place = kept.next;
            kept.next += 1;
            let own = kept.scopes.entry(key.scope().to_owned()).or_default();
            own.insert(place, key.clone());
            kept.snapshots.insert(key.clone(), (place, snapshot));
            while kept.snapshots.len() > self.max
                && let Some(oldest) = kept.oldest_of_the_largest()
            {
                kept.remove(&oldest);
            }
            Ok(())
        })
    }

    fn load<'a>(&'a self, key: &'a ThreadKey) -> BoxFuture<'a, Result<Option<ThreadSnapshot>>> {
        Box::pin(async move {
            let kept = self.lock();
            Ok(kept
                .snapshots
                .get(key)
                .map(|(_, snapshot)| snapshot.clone()))
        })
    }

    fn delete<'a>(&'a self, key: &'a ThreadKey) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move { Ok(self.lock().remove(key)) })
    }

    fn clear<'a>(&'a self, scope: Option<&'a str>) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            if scope == Some("") {
                let text = "scope must be a non-empty string.";
                return Err(Error::new(ErrorKind::InvalidValue, text));
            }
            let mut kept = self.lock();
            let Some(scope) = scope else {
                kept.snapshots.clear();
                kept.scopes.clear();
                return Ok(());
            };
            for key in kept.scopes.remove(scope).unwrap_or_default().values() {
                kept.snapshots.remove(key);
            }
            Ok(())
        })
    }
}
