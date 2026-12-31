//! A cache in the memory of the program.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::{Mutex, MutexGuard, PoisonError};

use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, CacheStore};

/// Keeps entries in the memory of the program. When it is full, the entry that nobody used for the longest time goes.
pub struct MemoryStore {
    limit: usize,
    entries: Mutex<Entries>,
}

#[derive(Default)]
struct Entries {
    /// Each value with the time of its last use.
    by_key: HashMap<String, (u64, Vec<u8>)>,
    /// The keys by the time of their last use.
    by_use: BTreeMap<u64, String>,
    clock: u64,
    bytes: usize,
}

impl Entries {
    fn remove(&mut self, key: &str) {
        if let Some((used, value)) = self.by_key.remove(key) {
            self.by_use.remove(&used);
            self.bytes -= value.len();
        }
    }

    fn insert(&mut self, key: &str, value: Vec<u8>) {
        self.remove(key);
        self.clock += 1;
        self.bytes += value.len();
        self.by_use.insert(self.clock, key.to_owned());
        self.by_key.insert(key.to_owned(), (self.clock, value));
    }
}

impl MemoryStore {
    /// A store with room for this number of bytes. The room for the keys does not count.
    #[must_use]
    pub fn new(max_bytes: usize) -> Self {
        Self {
            limit: max_bytes,
            entries: Mutex::default(),
        }
    }

    /// The number of entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.lock().by_key.len()
    }

    /// True without entries.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Forgets everything.
    pub fn clear(&self) {
        *self.lock() = Entries::default();
    }

    fn lock(&self) -> MutexGuard<'_, Entries> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl fmt::Debug for MemoryStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MemoryStore")
            .field("limit", &self.limit)
            .field("entries", &self.len())
            .finish()
    }
}

impl CacheStore for MemoryStore {
    fn get<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Option<Vec<u8>>>> {
        let mut entries = self.lock();
        let found = entries.by_key.get(key).map(|(_, value)| value.clone());
        if let Some(value) = &found {
            entries.insert(key, value.clone());
        }
        Box::pin(std::future::ready(Ok(found)))
    }

    fn set<'a>(&'a self, key: &'a str, value: Vec<u8>) -> BoxFuture<'a, Result<()>> {
        let mut entries = self.lock();
        // A value that is bigger than the store would push out all others and then itself.
        if value.len() <= self.limit {
            entries.insert(key, value);
            while entries.bytes > self.limit
                && let Some((_, oldest)) = entries.by_use.pop_first()
            {
                entries.remove(&oldest);
            }
        } else {
            entries.remove(key);
        }
        Box::pin(std::future::ready(Ok(())))
    }
}
