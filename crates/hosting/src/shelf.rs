//! Values in memory, with a limit.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::hash::Hash;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use agent_framework_core::{Clock, SystemClock};

/// How much a [`Shelf`] keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShelfLimits {
    /// The most values. The one that nobody used for the longest time goes first.
    pub entries: usize,
    /// How long a value stays that nobody uses. Without it, only the number counts.
    pub idle: Option<Duration>,
}

impl Default for ShelfLimits {
    /// 1000 values, one hour.
    fn default() -> Self {
        Self {
            entries: 1000,
            idle: Some(Duration::from_hours(1)),
        }
    }
}

/// Keeps values in memory. A value that is too old, or one too many, goes away by itself.
pub struct Shelf<K, V> {
    limits: ShelfLimits,
    clock: Arc<dyn Clock>,
    rows: Mutex<Rows<K, V>>,
}

struct Rows<K, V> {
    values: HashMap<K, Row<V>>,
    /// The keys in the order of their last use.
    order: BTreeMap<u64, K>,
    uses: u64,
}

struct Row<V> {
    value: V,
    used: u64,
    at: Instant,
}

impl<K, V> fmt::Debug for Shelf<K, V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Shelf")
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}

impl<K: Clone + Eq + Hash, V: Clone> Default for Shelf<K, V> {
    fn default() -> Self {
        Self::new(ShelfLimits::default())
    }
}

impl<K: Clone + Eq + Hash, V: Clone> Shelf<K, V> {
    /// An empty shelf.
    #[must_use]
    pub fn new(limits: ShelfLimits) -> Self {
        Self::with_clock(limits, Arc::new(SystemClock))
    }

    /// An empty shelf with a clock of the program.
    #[must_use]
    pub fn with_clock(limits: ShelfLimits, clock: Arc<dyn Clock>) -> Self {
        let rows = Rows {
            values: HashMap::new(),
            order: BTreeMap::new(),
            uses: 0,
        };
        Self {
            limits,
            clock,
            rows: Mutex::new(rows),
        }
    }

    fn rows(&self) -> MutexGuard<'_, Rows<K, V>> {
        self.rows.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes a value and counts it as used.
    pub fn get(&self, key: &K) -> Option<V> {
        let now = self.clock.now();
        let mut rows = self.rows();
        let old = rows.take_old(self.limits.idle, now);
        let value = rows.touch(key, now);
        drop(rows);
        // The value of a program can use this shelf when it is dropped.
        drop(old);
        value
    }

    /// Puts a value here. It gives the one that was here before.
    pub fn put(&self, key: K, value: V) -> Option<V> {
        let now = self.clock.now();
        let mut rows = self.rows();
        let mut old = rows.take_old(self.limits.idle, now);
        let before = rows.remove(&key);
        rows.insert(key, value, now);
        while rows.values.len() > self.limits.entries.max(1) {
            let Some(value) = rows.take_first() else {
                break;
            };
            old.push(value);
        }
        drop(rows);
        drop(old);
        before
    }

    /// All values whose key is wanted, in no order. It does not count as a use.
    pub fn find(&self, is_wanted: impl Fn(&K) -> bool) -> Vec<V> {
        let now = self.clock.now();
        let mut rows = self.rows();
        let old = rows.take_old(self.limits.idle, now);
        let wanted = rows.values.iter().filter(|(key, _)| is_wanted(key));
        let found = wanted.map(|(_, row)| row.value.clone()).collect();
        drop(rows);
        drop(old);
        found
    }

    /// Takes a value away.
    pub fn remove(&self, key: &K) -> Option<V> {
        self.rows().remove(key)
    }

    /// How many values are here. Old ones count until somebody uses the shelf.
    #[must_use]
    pub fn len(&self) -> usize {
        self.rows().values.len()
    }

    /// True when nothing is here.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl<K: Clone + Eq + Hash, V: Clone> Rows<K, V> {
    fn insert(&mut self, key: K, value: V, now: Instant) {
        self.uses += 1;
        let used = self.uses;
        self.order.insert(used, key.clone());
        let at = now;
        self.values.insert(key, Row { value, used, at });
    }

    fn touch(&mut self, key: &K, now: Instant) -> Option<V> {
        let row = self.values.get_mut(key)?;
        self.uses += 1;
        let before = std::mem::replace(&mut row.used, self.uses);
        row.at = now;
        let value = row.value.clone();
        if let Some(key) = self.order.remove(&before) {
            self.order.insert(self.uses, key);
        }
        Some(value)
    }

    fn remove(&mut self, key: &K) -> Option<V> {
        let row = self.values.remove(key)?;
        self.order.remove(&row.used);
        Some(row.value)
    }

    fn take_first(&mut self) -> Option<V> {
        let (_, key) = self.order.pop_first()?;
        self.values.remove(&key).map(|row| row.value)
    }

    /// The order of the last use is also the order of the age.
    fn take_old(&mut self, idle: Option<Duration>, now: Instant) -> Vec<V> {
        let mut old = Vec::new();
        let Some(idle) = idle else {
            return old;
        };
        while let Some((_, key)) = self.order.first_key_value() {
            let row = self.values.get(key);
            if row.is_some_and(|row| now.saturating_duration_since(row.at) < idle) {
                break;
            }
            old.extend(self.take_first());
        }
        old
    }
}
