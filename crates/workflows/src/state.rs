//! The values that all executors of a workflow share.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::finite_json;
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// The shared state of a workflow.
///
/// A change is visible at once for all executors, but it counts only when its round ends well. A failed round leaves no trace. All
/// clones are the same state. Values are JSON, so nobody can change a value in the state through a value outside of it.
#[derive(Clone, Default)]
pub struct State(Arc<Mutex<Maps>>);

#[derive(Default)]
struct Maps {
    committed: JsonMap,
    /// `None` marks a deleted key.
    pending: BTreeMap<String, Option<Value>>,
}

impl State {
    /// An empty state.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, Maps> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Sets a value.
    ///
    /// # Errors
    ///
    /// The value has no JSON form.
    pub fn set<T: Serialize>(&self, key: impl Into<String>, value: T) -> Result<()> {
        let value = finite_json(&value)?;
        self.lock().pending.insert(key.into(), Some(value));
        Ok(())
    }

    /// Reads a value.
    ///
    /// # Errors
    ///
    /// The value has another type.
    pub fn get<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        let value = self.json(key);
        value.map_or(Ok(None), |value| Ok(Some(serde_json::from_value(value)?)))
    }

    /// Reads a value as JSON.
    #[must_use]
    pub fn json(&self, key: &str) -> Option<Value> {
        let maps = self.lock();
        match maps.pending.get(key) {
            Some(pending) => pending.clone(),
            None => maps.committed.get(key).cloned(),
        }
    }

    /// True when the key has a value.
    #[must_use]
    pub fn has(&self, key: &str) -> bool {
        let maps = self.lock();
        match maps.pending.get(key) {
            Some(pending) => pending.is_some(),
            None => maps.committed.contains_key(key),
        }
    }

    /// Deletes a key.
    ///
    /// # Errors
    ///
    /// The key has no value.
    pub fn delete(&self, key: &str) -> Result<()> {
        if !self.has(key) {
            let message = format!("Key '{key}' not found in state");
            return Err(Error::new(ErrorKind::InvalidValue, message));
        }
        // Also for a key that is new: another executor of the round can have written it.
        self.lock().pending.insert(key.to_owned(), None);
        Ok(())
    }

    /// Removes everything at once, also what counts already.
    pub fn clear(&self) {
        *self.lock() = Maps::default();
    }

    /// Makes all changes count. The runner does this after each good round.
    pub fn commit(&self) {
        let mut maps = self.lock();
        for (key, value) in std::mem::take(&mut maps.pending) {
            match value {
                Some(value) => {
                    maps.committed.insert(key, value);
                }
                None => {
                    maps.committed.remove(&key);
                }
            }
        }
    }

    /// All changes since the last commit. `None` marks a deleted key.
    ///
    /// A host that runs an executor in another process sends them back. A value that was set again to the same value is there, too.
    #[must_use]
    pub fn changes(&self) -> BTreeMap<String, Option<Value>> {
        self.lock().pending.clone()
    }

    /// Forgets all changes since the last commit.
    pub fn discard(&self) {
        self.lock().pending.clear();
    }

    /// A copy of what counts. Changes of a round that still runs are not in it.
    #[must_use]
    pub fn export(&self) -> JsonMap {
        self.lock().committed.clone()
    }

    /// Adds values that count at once.
    pub fn import(&self, values: JsonMap) {
        self.lock().committed.extend(values);
    }
}

impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let maps = self.lock();
        f.debug_struct("State")
            .field("committed", &maps.committed.keys().collect::<Vec<_>>())
            .field("pending", &maps.pending.keys().collect::<Vec<_>>())
            .finish()
    }
}
