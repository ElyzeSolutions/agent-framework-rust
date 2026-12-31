//! Runs of one conversation go one after the other, also when two agents share it.
//!
//! GitHub Copilot has one object for each conversation, and each run gives it new functions for its tools. Two runs at the same time
//! would mix their tools.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, LazyLock, Mutex, PoisonError, Weak};

use agent_framework_core::Session;
use agent_framework_core::types::{Error, ErrorKind, Result};
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard};

/// Everybody who holds a lock or waits for it keeps it alive.
static LOCKS: LazyLock<Mutex<HashMap<Id, Weak<AsyncMutex<()>>>>> = LazyLock::new(Mutex::default);

/// What a run can lock.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Id {
    /// This session of the framework, and not a copy with the same name that a tool works with. Its first run makes the conversation.
    Session(Session),
    /// A conversation of GitHub Copilot. Two sessions can have the same one.
    Conversation(String),
}

impl Eq for Id {}

impl Hash for Id {
    fn hash<H: Hasher>(&self, state: &mut H) {
        match self {
            Self::Session(session) => session.id().hash(state),
            Self::Conversation(id) => id.hash(state),
        }
    }
}

tokio::task_local! {
    /// The locks of the run that called this tool.
    static OUTER: Vec<Id>;
}

/// The locks of a run. The drop opens them.
#[derive(Default)]
#[must_use = "the locks open when this value is dropped"]
pub(crate) struct Locks(Vec<(Id, Entry)>);

struct Entry {
    // The guard goes first, so the entry of the map can go after it.
    guard: Option<OwnedMutexGuard<()>>,
    lock: Arc<AsyncMutex<()>>,
}

impl Locks {
    /// Waits until no other run uses this.
    ///
    /// # Errors
    ///
    /// The run is inside of a tool of the run that uses it. It would wait for itself.
    pub(crate) async fn add(&mut self, id: Id) -> Result<()> {
        if self.0.iter().any(|(known, _)| *known == id) {
            return Ok(());
        }
        if OUTER.try_with(|outer| outer.contains(&id)).unwrap_or(false) {
            let text = "The run that called this tool uses the same session. Give the inner run its own session.";
            return Err(Error::new(ErrorKind::AgentInvalidRequest, text));
        }
        let lock = {
            let mut locks = LOCKS.lock().unwrap_or_else(PoisonError::into_inner);
            let known = locks.get(&id).and_then(Weak::upgrade);
            known.unwrap_or_else(|| {
                let lock = Arc::default();
                locks.insert(id.clone(), Arc::downgrade(&lock));
                lock
            })
        };
        // It is in the list before the wait, so the drop also cleans up after a run that stopped here.
        let entry = Entry {
            guard: None,
            lock: Arc::clone(&lock),
        };
        self.0.push((id, entry));
        let guard = lock.lock_owned().await;
        if let Some((_, entry)) = self.0.last_mut() {
            entry.guard = Some(guard);
        }
        Ok(())
    }

    pub(crate) fn ids(&self) -> Vec<Id> {
        let mut ids: Vec<_> = self.0.iter().map(|(id, _)| id.clone()).collect();
        // A tool can call an agent whose tool calls the first agent again.
        ids.extend(OUTER.try_with(Clone::clone).unwrap_or_default());
        ids
    }
}

impl Drop for Locks {
    fn drop(&mut self) {
        let mut locks = LOCKS.lock().unwrap_or_else(PoisonError::into_inner);
        for (id, entry) in self.0.drain(..) {
            let weak = Arc::downgrade(&entry.lock);
            drop(entry.guard);
            drop(entry.lock);
            let is_unused = weak.strong_count() == 0;
            if is_unused && locks.get(&id).is_some_and(|known| known.ptr_eq(&weak)) {
                locks.remove(&id);
            }
        }
    }
}

/// Runs a tool of a run that has these locks.
pub(crate) async fn inside<F: Future>(ids: Vec<Id>, tool: F) -> F::Output {
    OUTER.scope(ids, tool).await
}
