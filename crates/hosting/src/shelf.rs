//! Values in memory, with a limit that all owners share.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::hash::Hash;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use agent_framework_agent::SessionKey;
use agent_framework_core::{Clock, SystemClock};

use crate::Owner;

/// How much a [`Shelf`] keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShelfLimits {
    /// The most values, for all owners together. One owner alone can use all of them. When they are full, the owner with the most
    /// values loses the one that was not used for the longest time.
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

type OwnerOf<K> = Box<dyn Fn(&K) -> Option<Owner> + Send + Sync>;
type Stays<V> = Box<dyn Fn(&V) -> bool + Send + Sync>;

/// Keeps values in memory. A value that is too old, or one too many, goes away by itself.
///
/// With [`shared_by`](Self::shared_by), a busy owner pushes out its own values and not the ones of others:
///
/// ```
/// use agent_framework_hosting::{Owner, Shelf, ShelfLimits};
///
/// # fn main() -> agent_framework_core::types::Result<()> {
/// let limits = ShelfLimits { entries: 3, idle: None };
/// let shelf = Shelf::new(limits).shared_by(|(owner, _): &(Owner, u32)| Some(owner.clone()));
/// let (ana, ben) = (Owner::new("ana")?, Owner::new("ben")?);
/// shelf.put((ben.clone(), 0), "note of ben");
/// for number in 0..9 {
///     shelf.put((ana.clone(), number), "note of ana");
/// }
/// assert_eq!(shelf.get(&(ben, 0)), Some("note of ben"));
/// # Ok(())
/// # }
/// ```
pub struct Shelf<K, V> {
    limits: ShelfLimits,
    clock: Arc<dyn Clock>,
    owner_of: OwnerOf<K>,
    stays: Stays<V>,
    rows: Mutex<Rows<K, V>>,
}

struct Rows<K, V> {
    values: HashMap<K, Row<V>>,
    /// The keys in the order of their last use.
    order: BTreeMap<u64, K>,
    /// The numbers of the last uses of each owner. No owner is an empty text, which an [`Owner`] never is.
    owners: HashMap<Arc<str>, BTreeSet<u64>>,
    ranks: BTreeSet<Rank>,
    uses: u64,
}

/// The owner with the most values is the last one. Of two with the same number, it is the one with the older value.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Rank {
    count: usize,
    oldest: Reverse<u64>,
    owner: Arc<str>,
}

struct Row<V> {
    value: V,
    owner: Arc<str>,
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
    /// An empty shelf. All values have one owner.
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
            owners: HashMap::new(),
            ranks: BTreeSet::new(),
            uses: 0,
        };
        Self {
            limits,
            clock,
            owner_of: Box::new(|_| None),
            stays: Box::new(|_| false),
            rows: Mutex::new(rows),
        }
    }

    /// Says who a key belongs to. Call it before the first value. Keys without an owner count as the ones of one more owner.
    #[must_use]
    pub fn shared_by(
        mut self,
        owner: impl Fn(&K) -> Option<Owner> + Send + Sync + 'static,
    ) -> Self {
        self.owner_of = Box::new(owner);
        self
    }

    /// Says which values never go away to make room, for example work that still runs. The program must limit their number: the shelf
    /// can have so many values more than its limit. They still go away when nobody uses them for too long.
    ///
    /// The function must not use this shelf.
    #[must_use]
    pub fn keeping(mut self, stays: impl Fn(&V) -> bool + Send + Sync + 'static) -> Self {
        self.stays = Box::new(stays);
        self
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
        let owner = (self.owner_of)(&key).map_or_else(Arc::default, Owner::into_text);
        let mut rows = self.rows();
        let mut old = rows.take_old(self.limits.idle, now);
        let before = rows.remove(&key);
        let new = rows.insert(key, value, Arc::clone(&owner), now);
        while rows.values.len() > self.limits.entries.max(1) {
            let Some(used) = rows.spare(&owner, new, &self.stays) else {
                break;
            };
            old.extend(rows.take(used));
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
    fn insert(&mut self, key: K, value: V, owner: Arc<str>, now: Instant) -> u64 {
        self.uses += 1;
        let used = self.uses;
        self.order.insert(used, key.clone());
        self.count(&owner, |numbers| {
            numbers.insert(used);
        });
        let row = Row {
            value,
            owner,
            used,
            at: now,
        };
        self.values.insert(key, row);
        used
    }

    /// Changes the numbers of an owner, and its rank with them.
    fn count(&mut self, owner: &Arc<str>, change: impl FnOnce(&mut BTreeSet<u64>)) {
        let numbers = self.owners.entry(Arc::clone(owner)).or_default();
        let rank = |numbers: &BTreeSet<u64>| {
            Some(Rank {
                count: numbers.len(),
                oldest: Reverse(*numbers.first()?),
                owner: Arc::clone(owner),
            })
        };
        if let Some(before) = rank(numbers) {
            self.ranks.remove(&before);
        }
        change(numbers);
        if let Some(after) = rank(numbers) {
            self.ranks.insert(after);
        } else {
            self.owners.remove(owner);
        }
    }

    fn touch(&mut self, key: &K, now: Instant) -> Option<V> {
        let row = self.values.get_mut(key)?;
        self.uses += 1;
        let used = self.uses;
        let before = std::mem::replace(&mut row.used, used);
        row.at = now;
        let (value, owner) = (row.value.clone(), Arc::clone(&row.owner));
        if let Some(key) = self.order.remove(&before) {
            self.order.insert(used, key);
        }
        self.count(&owner, |numbers| {
            numbers.remove(&before);
            numbers.insert(used);
        });
        Some(value)
    }

    fn remove(&mut self, key: &K) -> Option<V> {
        let used = self.values.get(key)?.used;
        self.take(used)
    }

    /// Takes the value with this number of its last use.
    fn take(&mut self, used: u64) -> Option<V> {
        let key = self.order.remove(&used)?;
        let row = self.values.remove(&key)?;
        self.count(&row.owner, |numbers| {
            numbers.remove(&used);
        });
        Some(row.value)
    }

    /// The value that makes room for the new one of this owner. An owner with fewer values than this one loses nothing.
    fn spare(&self, owner: &str, new: u64, stays: &Stays<V>) -> Option<u64> {
        let oldest = |owner: &str| {
            let mut numbers = self.owners.get(owner)?.iter().copied();
            numbers.find(|used| {
                let row = self.order.get(used).and_then(|key| self.values.get(key));
                *used != new && row.is_some_and(|row| !stays(&row.value))
            })
        };
        let own = self.owners.get(owner).map_or(0, BTreeSet::len);
        let mut ranks = self.ranks.iter().rev().peekable();
        // Of all owners with the most values, the one who wants room comes first.
        if ranks.peek().is_some_and(|rank| rank.count == own)
            && let Some(used) = oldest(owner)
        {
            return Some(used);
        }
        let mut larger = ranks.take_while(|rank| rank.count >= own);
        larger.find_map(|rank| oldest(&rank.owner))
    }

    /// The order of the last use is also the order of the age.
    fn take_old(&mut self, idle: Option<Duration>, now: Instant) -> Vec<V> {
        let mut old = Vec::new();
        let Some(idle) = idle else {
            return old;
        };
        while let Some((used, key)) = self.order.first_key_value() {
            let row = self.values.get(key);
            if row.is_some_and(|row| now.saturating_duration_since(row.at) < idle) {
                break;
            }
            let used = *used;
            old.extend(self.take(used));
        }
        old
    }
}

/// Who shares a shelf of sessions: all owners of the key but the agent and the workflow, because one person can use many of them.
pub(crate) fn owner_of(key: &SessionKey) -> Option<Owner> {
    use std::fmt::Write as _;

    let mut text = String::new();
    for (name, value) in key.owners() {
        if !matches!(name.as_str(), "agent" | "workflow") {
            // A `String` takes each text. The length keeps two pairs apart.
            let _ = write!(text, "{name}:{}:{value};", value.len());
        }
    }
    Owner::new(text).ok()
}
