//! Keeps the scopes of a person for a while.

use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, Clock, SystemClock};
use serde_json::Value;
use sha2::{Digest as _, Sha256};

use crate::model::ProtectionScopesRequest;

/// The longest time that an entry stays.
const LONGEST: Duration = Duration::from_hours(24 * 365);

/// Keeps JSON for a time. Write your own for a cache that several processes share.
///
/// A failure is not dangerous: the check then asks the service, and the failure is in the log.
pub trait PurviewCache: Send + Sync {
    /// The value of a key, when it is there and not too old.
    fn get<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Option<Value>>>;

    /// Keeps a value for this time.
    fn set<'a>(&'a self, key: &'a str, value: Value, time: Duration) -> BoxFuture<'a, Result<()>>;

    /// Forgets a value.
    fn remove<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<()>>;
}

#[deny(clippy::missing_trait_methods)]
impl<T: PurviewCache + ?Sized> PurviewCache for Arc<T> {
    fn get<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Option<Value>>> {
        (**self).get(key)
    }

    fn set<'a>(&'a self, key: &'a str, value: Value, time: Duration) -> BoxFuture<'a, Result<()>> {
        (**self).set(key, value, time)
    }

    fn remove<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<()>> {
        (**self).remove(key)
    }
}

/// The key of the scopes for this request. The person and the tenant are a part of it, but nobody can read them there.
#[must_use]
pub fn scopes_key(request: &ProtectionScopesRequest) -> String {
    // A value with only texts and numbers always has a JSON form. `Value` gives the keys one order.
    let json = serde_json::to_value(request).unwrap_or_default();
    let mut key = "purview:protection_scopes:".to_owned();
    for byte in Sha256::digest(json.to_string()) {
        key.extend(
            [byte >> 4, byte & 15]
                .map(|half| char::from_digit(half.into(), 16))
                .into_iter()
                .flatten(),
        );
    }
    key
}

/// A cache in the memory of this process. When it is full, the entries that end first go first.
pub struct MemoryCache {
    clock: Arc<dyn Clock>,
    max_bytes: usize,
    entries: Mutex<Entries>,
}

#[derive(Default)]
struct Entries {
    by_key: HashMap<String, Entry>,
    /// The same entries, the first one to end first.
    by_end: BTreeSet<(Instant, String)>,
    bytes: usize,
}

struct Entry {
    value: Value,
    end: Instant,
    bytes: usize,
}

impl MemoryCache {
    /// An empty cache that keeps at most this number of bytes of JSON.
    #[must_use]
    pub fn new(max_bytes: usize) -> Self {
        Self {
            clock: Arc::new(SystemClock),
            max_bytes,
            entries: Mutex::default(),
        }
    }

    /// Uses another clock.
    #[must_use]
    pub fn with_clock(mut self, clock: impl Clock + 'static) -> Self {
        self.clock = Arc::new(clock);
        self
    }

    /// How many bytes of JSON are in the cache.
    #[must_use]
    pub fn bytes(&self) -> usize {
        self.change(|entries| entries.bytes)
    }

    fn change<T>(&self, change: impl FnOnce(&mut Entries) -> T) -> T {
        change(&mut self.entries.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl Entries {
    fn remove(&mut self, key: &str) {
        if let Some((key, entry)) = self.by_key.remove_entry(key) {
            self.bytes = self.bytes.saturating_sub(entry.bytes);
            self.by_end.remove(&(entry.end, key));
        }
    }

    fn remove_old(&mut self, now: Instant) {
        while let Some((end, key)) = self.by_end.first().cloned()
            && end <= now
        {
            self.remove(&key);
        }
    }

    fn set(&mut self, key: &str, entry: Entry, max_bytes: usize) {
        self.remove(key);
        if entry.bytes > max_bytes {
            return;
        }
        while self.bytes.saturating_add(entry.bytes) > max_bytes
            && let Some((_, first)) = self.by_end.first().cloned()
        {
            self.remove(&first);
        }
        self.bytes += entry.bytes;
        self.by_end.insert((entry.end, key.to_owned()));
        self.by_key.insert(key.to_owned(), entry);
    }
}

impl PurviewCache for MemoryCache {
    fn get<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Option<Value>>> {
        let now = self.clock.now();
        let value = self.change(|entries| {
            entries.remove_old(now);
            entries.by_key.get(key).map(|entry| entry.value.clone())
        });
        Box::pin(async { Ok(value) })
    }

    fn set<'a>(&'a self, key: &'a str, value: Value, time: Duration) -> BoxFuture<'a, Result<()>> {
        let now = self.clock.now();
        let bytes = value.to_string().len();
        let end = now + time.min(LONGEST);
        self.change(|entries| {
            entries.remove_old(now);
            entries.set(key, Entry { value, end, bytes }, self.max_bytes);
        });
        Box::pin(async { Ok(()) })
    }

    fn remove<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<()>> {
        self.change(|entries| entries.remove(key));
        Box::pin(async { Ok(()) })
    }
}

impl fmt::Debug for MemoryCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MemoryCache")
            .field("bytes", &self.bytes())
            .field("max_bytes", &self.max_bytes)
            .finish_non_exhaustive()
    }
}
