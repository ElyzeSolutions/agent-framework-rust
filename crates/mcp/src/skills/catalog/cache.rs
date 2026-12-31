//! Answers of a server that are fresh for some time.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use agent_framework_core::types::Result;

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
#[derive(Clone)]
pub(super) struct Entry<V> {
    pub(super) value: V,
    pub(super) bytes: usize,
    pub(super) until: Until,
}

/// A reader holds the lock while it asks the server. The next ones wait in their order, and then use what it stored.
type Slot<V> = tokio::sync::Mutex<Option<Entry<V>>>;

#[derive(Default)]
struct Totals {
    entries: usize,
    bytes: usize,
}

/// Keeps one value for each key. An old value counts too, until a new one takes its place.
pub(super) struct Cache<V> {
    max_entries: usize,
    max_bytes: usize,
    slots: Mutex<HashMap<String, Arc<Slot<V>>>>,
    totals: Mutex<Totals>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<V: Clone> Cache<V> {
    pub(super) fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            max_entries,
            max_bytes,
            slots: Mutex::default(),
            totals: Mutex::default(),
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
        let mut entry = reader.slot.lock().await;
        if let Some(entry) = &*entry
            && is_fresh(entry.until, now())
        {
            return Ok(entry.value.clone());
        }
        let new = load(entry.as_ref().map(|entry| entry.value.clone())).await?;
        self.make_room(key, entry.as_ref().map(|entry| entry.bytes), new.bytes)?;
        let value = new.value.clone();
        *entry = Some(new);
        Ok(value)
    }

    /// Checks the limits and counts the new value.
    fn make_room(&self, key: &str, old: Option<usize>, new: usize) -> Result<()> {
        let mut totals = lock(&self.totals);
        if old.is_none() && totals.entries >= self.max_entries {
            let limit = self.max_entries;
            return Err(wrong(format!(
                "Keeping '{key}' would exceed the limit of {limit} entries."
            )));
        }
        let others = totals.bytes.saturating_sub(old.unwrap_or_default());
        let bytes = others.saturating_add(new);
        if bytes > self.max_bytes {
            let limit = self.max_bytes;
            return Err(wrong(format!(
                "Keeping '{key}' would exceed the total size limit of {limit} bytes."
            )));
        }
        totals.bytes = bytes;
        totals.entries += usize::from(old.is_none());
        Ok(())
    }

    fn reader(&self, key: &str) -> Reader<'_, V> {
        let slot = Arc::clone(lock(&self.slots).entry(key.to_owned()).or_default());
        Reader {
            cache: self,
            key: key.to_owned(),
            slot,
        }
    }
}

/// Somebody who reads or waits. The last one takes an empty slot away: the model invents names, and they must not fill the memory.
struct Reader<'a, V> {
    cache: &'a Cache<V>,
    key: String,
    slot: Arc<Slot<V>>,
}

impl<V> Drop for Reader<'_, V> {
    fn drop(&mut self) {
        let mut slots = lock(&self.cache.slots);
        let is_empty = self.slot.try_lock().is_ok_and(|entry| entry.is_none());
        // One is in the map and one is here. A new reader needs the lock of the map.
        if is_empty && Arc::strong_count(&self.slot) == 2 {
            slots.remove(&self.key);
        }
    }
}
