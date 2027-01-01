//! The last state of each conversation.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_hosting::{Owner, Shelf, ShelfLimits, json_bytes};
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
impl<S: SnapshotStore + ?Sized> SnapshotStore for Arc<S> {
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
/// When it is full, the scope with the most threads loses the one that was not used for the longest time. So a person with many threads
/// pushes out own ones, and not the one of another person. The bytes of all snapshots together have a limit too, and there the scope
/// with the most bytes loses a thread.
pub struct MemorySnapshots {
    max: usize,
    total: usize,
    kept: Shelf<ThreadKey, Arc<Kept>>,
}

struct Kept {
    key: ThreadKey,
    snapshot: ThreadSnapshot,
    bytes: usize,
}

impl MemorySnapshots {
    /// How many threads are kept without another number.
    pub const DEFAULT_MAX: usize = 1_000;

    /// A store for [`DEFAULT_MAX`](Self::DEFAULT_MAX) threads.
    #[must_use]
    pub fn new() -> Self {
        Self::of(Self::DEFAULT_MAX)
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
        Ok(Self::of(max))
    }

    fn of(max: usize) -> Self {
        let limits = ShelfLimits {
            entries: max,
            idle: None,
        };
        let kept = Shelf::new(limits).shared_by(|key: &ThreadKey| Owner::new(key.scope()).ok());
        Self {
            max,
            total: usize::MAX,
            kept,
        }
        .total_bytes(1024 * 1024 * 1024)
    }

    /// The most bytes of the JSON of all snapshots together. Without this setting: 1 GiB. To save a snapshot that is larger alone is an
    /// error, and the last one of its thread stays.
    ///
    /// Call it before the first snapshot.
    #[must_use]
    pub fn total_bytes(mut self, most: usize) -> Self {
        self.total = most;
        self.kept = self.kept.weighing(most, |kept| kept.bytes);
        self
    }

    fn keep(&self, key: &ThreadKey, snapshot: ThreadSnapshot) -> Result<()> {
        let bytes = json_bytes(&snapshot)?;
        if bytes > self.total {
            let text = "The snapshot is larger than the store of the snapshots allows.";
            return Err(Error::new(ErrorKind::Storage, text));
        }
        let key = key.clone();
        let kept = Kept {
            key: key.clone(),
            snapshot,
            bytes,
        };
        self.kept.put(key, Arc::new(kept));
        Ok(())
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
            .field("total_bytes", &self.total)
            .field("threads", &self.kept.len())
            .finish_non_exhaustive()
    }
}

impl SnapshotStore for MemorySnapshots {
    fn save<'a>(
        &'a self,
        key: &'a ThreadKey,
        snapshot: ThreadSnapshot,
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move { self.keep(key, snapshot) })
    }

    fn load<'a>(&'a self, key: &'a ThreadKey) -> BoxFuture<'a, Result<Option<ThreadSnapshot>>> {
        Box::pin(async move { Ok(self.kept.get(key).map(|kept| kept.snapshot.clone())) })
    }

    fn delete<'a>(&'a self, key: &'a ThreadKey) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move { Ok(self.kept.remove(key).is_some()) })
    }

    fn clear<'a>(&'a self, scope: Option<&'a str>) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            if scope == Some("") {
                let text = "scope must be a non-empty string.";
                return Err(Error::new(ErrorKind::InvalidValue, text));
            }
            let is_wanted = |key: &ThreadKey| scope.is_none_or(|scope| key.scope() == scope);
            for kept in self.kept.find(is_wanted) {
                self.kept.remove(&kept.key);
            }
            Ok(())
        })
    }
}
