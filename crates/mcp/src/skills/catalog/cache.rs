//! Answers of a server that are fresh for some time.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use agent_framework_core::types::Result;

use super::store::{Kept, Store};
use super::wrong;

/// When an answer is too old. `None`: never.
pub(super) type Until = Option<Instant>;

/// The time counts from the moment when the answer arrived. A time that no clock can show is "never".
pub(super) fn until(received: Instant, ttl: Duration) -> Until {
    received.checked_add(ttl)
}

pub(super) fn is_fresh(until: Until, now: Instant) -> bool {
    until.is_none_or(|until| until > now)
}

/// The end that comes first.
pub(super) fn earlier(a: Until, b: Until) -> Until {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (one, None) | (None, one) => one,
    }
}

/// A value, and how long it is fresh.
pub(super) struct Entry<V> {
    pub(super) value: V,
    /// The bytes that count for the limit of the skill.
    pub(super) bytes: usize,
    /// All bytes, for the limit of the catalog.
    pub(super) weight: usize,
    pub(super) until: Until,
}

/// A reader holds the lock while it asks the server. The next ones wait in their order, and then use what it stored.
type Slot<V> = tokio::sync::Mutex<Option<Kept<Stored<V>>>>;

/// What the store holds.
struct Stored<V> {
    entry: Entry<V>,
    counted: Counted<V>,
}

#[derive(Default)]
struct Totals {
    entries: usize,
    bytes: usize,
}

/// Keeps one value for each key. An old value counts too, until a new one takes its place or the store lets it go.
pub(super) struct Cache<V> {
    store: Arc<Store>,
    inner: Arc<Inner<V>>,
}

struct Inner<V> {
    max_entries: usize,
    max_bytes: usize,
    slots: Mutex<HashMap<String, Arc<Slot<V>>>>,
    totals: Mutex<Totals>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// True when the slot has no value and nobody works with it.
fn is_empty<V>(slot: &Slot<V>) -> bool {
    let value = slot.try_lock();
    value.is_ok_and(|value| value.as_ref().is_none_or(Kept::is_gone))
}

impl<V: Clone + Send + Sync + 'static> Cache<V> {
    pub(super) fn new(store: &Arc<Store>, max_entries: usize, max_bytes: usize) -> Self {
        let inner = Inner {
            max_entries,
            max_bytes,
            slots: Mutex::default(),
            totals: Mutex::default(),
        };
        Self {
            store: Arc::clone(store),
            inner: Arc::new(inner),
        }
    }

    /// The value of a key. When there is no fresh one, `load` gets the old one and gives a new one.
    ///
    /// Nothing changes when `load` fails, when the new value is too large, or when the caller goes away.
    pub(super) async fn get<L>(
        &self,
        key: &str,
        now: impl Fn() -> Instant,
        load: impl FnOnce(Option<V>) -> L,
    ) -> Result<V>
    where
        L: Future<Output = Result<Entry<V>>>,
    {
        let reader = self.reader(key);
        let mut place = reader.slot.lock().await;
        let old = place.as_ref().and_then(Kept::get);
        if let Some(old) = &old
            && is_fresh(old.entry.until, now())
        {
            return Ok(old.entry.value.clone());
        }
        let entry = load(old.as_ref().map(|old| old.entry.value.clone())).await?;
        let counted = self.count(key, old.as_deref(), entry.bytes)?;
        // The old value makes room for the new one.
        *place = None;
        drop(old);
        let (value, weight) = (entry.value.clone(), entry.weight);
        let new = Arc::new(Stored { entry, counted });
        *place = Some(self.store.keep(&new, weight));
        Ok(value)
    }

    /// Checks the limits and counts the new value in place of the old one.
    fn count(&self, key: &str, old: Option<&Stored<V>>, new: usize) -> Result<Counted<V>> {
        let inner = &self.inner;
        let mut totals = lock(&inner.totals);
        let old_bytes = old.map_or(0, |old| old.counted.bytes);
        let entries = totals.entries.saturating_sub(usize::from(old.is_some()));
        let bytes = totals.bytes.saturating_sub(old_bytes).saturating_add(new);
        if entries >= inner.max_entries {
            let limit = inner.max_entries;
            return Err(wrong(format!(
                "Keeping '{key}' would exceed the limit of {limit} entries."
            )));
        }
        if bytes > inner.max_bytes {
            let limit = inner.max_bytes;
            return Err(wrong(format!(
                "Keeping '{key}' would exceed the total size limit of {limit} bytes."
            )));
        }
        *totals = Totals {
            entries: entries + 1,
            bytes,
        };
        if let Some(old) = old {
            old.counted.is_over.store(true, Ordering::Release);
        }
        drop(totals);
        Ok(Counted {
            cache: Arc::downgrade(inner),
            key: key.to_owned(),
            bytes: new,
            is_over: AtomicBool::new(false),
        })
    }

    fn reader(&self, key: &str) -> Reader<'_, V> {
        let slot = Arc::clone(lock(&self.inner.slots).entry(key.to_owned()).or_default());
        Reader {
            cache: &self.inner,
            key: key.to_owned(),
            slot,
        }
    }
}

/// The part of a value in the totals of its skill. It ends with the value, also when the store lets it go.
struct Counted<V> {
    cache: Weak<Inner<V>>,
    key: String,
    bytes: usize,
    /// A new value took its place in the totals.
    is_over: AtomicBool,
}

impl<V> Drop for Counted<V> {
    fn drop(&mut self) {
        let Some(cache) = self.cache.upgrade() else {
            return;
        };
        if !*self.is_over.get_mut() {
            let mut totals = lock(&cache.totals);
            totals.entries = totals.entries.saturating_sub(1);
            totals.bytes = totals.bytes.saturating_sub(self.bytes);
        }
        let mut slots = lock(&cache.slots);
        // Only the map has the slot, so nobody reads or waits.
        let is_unused = |slot: &Arc<Slot<V>>| Arc::strong_count(slot) == 1 && is_empty(slot);
        if slots.get(&self.key).is_some_and(is_unused) {
            slots.remove(&self.key);
        }
    }
}

/// Somebody who reads or waits. The last one takes an empty slot away: the model invents names, and they must not fill the memory.
struct Reader<'a, V> {
    cache: &'a Inner<V>,
    key: String,
    slot: Arc<Slot<V>>,
}

impl<V> Drop for Reader<'_, V> {
    fn drop(&mut self) {
        let mut slots = lock(&self.cache.slots);
        // One is in the map and one is here. A new reader needs the lock of the map.
        if is_empty(&self.slot) && Arc::strong_count(&self.slot) == 2 {
            slots.remove(&self.key);
        }
    }
}
