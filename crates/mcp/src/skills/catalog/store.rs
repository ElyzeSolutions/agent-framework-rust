//! One limit for all that a catalog keeps: the lists and the files of all skills and all persons.

use std::any::Any;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

/// How much a [`McpSkillCatalog`](super::McpSkillCatalog) keeps in total, for all skills and all keys.
///
/// When it is full, what nobody used for the longest time goes first, and the next use asks the server again. So it is never an error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogCache {
    /// The most bytes of all lists and files. A larger file is given to the model and not kept. Zero: the cache keeps nothing. `None`: no
    /// limit. The default is 128 MiB.
    pub bytes: Option<usize>,
    /// The most entries. Each file and each list of a key is one. Zero: the cache keeps nothing. `None`: no limit. The default is 10,000.
    pub entries: Option<usize>,
}

impl Default for CatalogCache {
    fn default() -> Self {
        Self {
            bytes: Some(128 * 1024 * 1024),
            entries: Some(10_000),
        }
    }
}

type Value = Arc<dyn Any + Send + Sync>;

struct Item {
    value: Value,
    bytes: usize,
    /// The moment of the last use, as a number that grows.
    used: u64,
}

#[derive(Default)]
struct State {
    items: HashMap<u64, Item>,
    /// The ids of the items, with the longest unused one first.
    by_use: BTreeMap<u64, u64>,
    bytes: usize,
    last: u64,
}

impl State {
    const fn next(&mut self) -> u64 {
        self.last += 1;
        self.last
    }

    fn remove(&mut self, id: u64) -> Option<Value> {
        let item = self.items.remove(&id)?;
        self.by_use.remove(&item.used);
        self.bytes = self.bytes.saturating_sub(item.bytes);
        Some(item.value)
    }

    fn remove_oldest(&mut self) -> Option<Value> {
        let (_, id) = self.by_use.pop_first()?;
        self.remove(id)
    }
}

/// Holds the values. Everybody else has only a [`Kept`], so a value can go away at any time and nobody has to wait for it.
#[derive(Default)]
pub(super) struct Store {
    limits: CatalogCache,
    state: Mutex<State>,
}

impl Store {
    pub(super) fn new(limits: CatalogCache) -> Self {
        Self {
            limits,
            state: Mutex::default(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Keeps a value while there is room for it. A value that is larger than the store takes the place of no other one.
    pub(super) fn keep<V: Send + Sync + 'static>(
        self: &Arc<Self>,
        value: &Arc<V>,
        bytes: usize,
    ) -> Kept<V> {
        let id = self.state().next();
        if self.limits.bytes != Some(0) && self.has_room(bytes, 1) {
            self.insert(id, Arc::<V>::clone(value), bytes);
        }
        Kept {
            store: Arc::clone(self),
            id,
            value: Arc::downgrade(value),
        }
    }

    fn has_room(&self, bytes: usize, entries: usize) -> bool {
        self.limits.bytes.is_none_or(|limit| bytes <= limit)
            && self.limits.entries.is_none_or(|limit| entries <= limit)
    }

    /// Makes room and puts a value in. The value alone is not larger than the store.
    fn insert(&self, id: u64, value: Value, bytes: usize) {
        loop {
            let mut state = self.state();
            let total = state.bytes.saturating_add(bytes);
            if self.has_room(total, state.items.len() + 1) {
                let used = state.next();
                state.bytes = total;
                state.by_use.insert(used, id);
                state.items.insert(id, Item { value, bytes, used });
                return;
            }
            let oldest = state.remove_oldest();
            // A list that goes away takes its files with it, and they need this lock.
            drop(state);
            if oldest.is_none() {
                return;
            }
        }
    }

    fn touch(&self, id: u64) {
        let mut state = self.state();
        let now = state.next();
        let Some(item) = state.items.get_mut(&id) else {
            return;
        };
        let before = std::mem::replace(&mut item.used, now);
        state.by_use.remove(&before);
        state.by_use.insert(now, id);
    }
}

/// The place of a value in the store. When it is dropped, the value leaves the store.
pub(super) struct Kept<V> {
    store: Arc<Store>,
    id: u64,
    value: Weak<V>,
}

impl<V> Kept<V> {
    /// The value, when it is still there. This counts as a use.
    pub(super) fn get(&self) -> Option<Arc<V>> {
        let value = self.value.upgrade()?;
        self.store.touch(self.id);
        Some(value)
    }

    pub(super) fn is_gone(&self) -> bool {
        self.value.strong_count() == 0
    }
}

impl<V> Drop for Kept<V> {
    fn drop(&mut self) {
        let value = self.store.state().remove(self.id);
        // The lock is free here. The value can have places in the store too.
        drop(value);
    }
}
