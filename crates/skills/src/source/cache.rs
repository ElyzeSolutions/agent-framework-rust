//! Keeps the answer of a slow source.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, Clock, SystemClock};
use tracing::warn;

use super::{SkillsSource, SkillsSourceContext};
use crate::Skill;

type Key = Option<String>;
type SelectKey = dyn Fn(&SkillsSourceContext) -> Key + Send + Sync;
type Skills = Vec<Arc<dyn Skill>>;

/// How much a [`CachingSkillsSource`] keeps in total, for all keys.
///
/// When it is full, the list that nobody used for the longest time goes first, and the next caller asks the source again. So it is never
/// an error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillsCacheLimits {
    /// The most bytes of all lists, see [`Skill::held_bytes`]. A larger list is given and not kept. Zero: the cache keeps nothing.
    /// `None`: no limit. The default is 128 MiB.
    pub bytes: Option<usize>,
    /// The most entries. Each list and each skill is one. Zero: the cache keeps nothing. `None`: no limit. The default is 10,000.
    pub entries: Option<usize>,
}

impl Default for SkillsCacheLimits {
    fn default() -> Self {
        Self {
            bytes: Some(128 * 1024 * 1024),
            entries: Some(10_000),
        }
    }
}

impl SkillsCacheLimits {
    fn allow(&self, size: Size) -> bool {
        self.bytes
            .is_none_or(|limit| limit > 0 && size.bytes <= limit)
            && self.entries.is_none_or(|limit| size.entries <= limit)
    }
}

#[derive(Clone, Copy, Default)]
struct Size {
    bytes: usize,
    entries: usize,
}

impl Size {
    fn of(key: &Key, skills: &Skills) -> Self {
        let bytes = skills.iter().map(Skill::held_bytes);
        Self {
            bytes: bytes.fold(key.as_ref().map_or(0, String::len), usize::saturating_add),
            entries: skills.len().saturating_add(1),
        }
    }

    const fn plus(self, other: Self) -> Self {
        Self {
            bytes: self.bytes.saturating_add(other.bytes),
            entries: self.entries.saturating_add(other.entries),
        }
    }

    const fn minus(self, other: Self) -> Self {
        Self {
            bytes: self.bytes.saturating_sub(other.bytes),
            entries: self.entries.saturating_sub(other.entries),
        }
    }
}

/// The list of one key.
struct Kept {
    stored: Instant,
    skills: Skills,
    size: Size,
    /// The moment of the last use, as a number that grows.
    used: u64,
}

#[derive(Default)]
struct State {
    lists: HashMap<Key, Kept>,
    /// One caller asks the inner source, the others with this key wait here.
    turns: HashMap<Key, Arc<tokio::sync::Mutex<()>>>,
    last: u64,
}

impl State {
    const fn next(&mut self) -> u64 {
        self.last += 1;
        self.last
    }

    /// Takes lists out until the rest has room, the longest unused one first. `key` was used now. When it has no room at all, only this
    /// one goes. The caller drops the lists when the lock is free.
    fn trim(&mut self, key: &Key, limits: &SkillsCacheLimits) -> Vec<Kept> {
        let own = self.lists.get(key).map(|kept| kept.size);
        if own.is_some_and(|size| !limits.allow(size)) {
            return self.lists.remove(key).into_iter().collect();
        }
        let sizes = self.lists.values().map(|kept| kept.size);
        let mut total = sizes.fold(Size::default(), Size::plus);
        if limits.allow(total) {
            return Vec::new();
        }
        let by_use = self
            .lists
            .iter()
            .map(|(key, kept)| (kept.used, key.clone()));
        let mut by_use: Vec<_> = by_use.collect();
        by_use.sort_unstable();
        let mut gone = Vec::new();
        for (_, key) in by_use {
            if limits.allow(total) {
                break;
            }
            if let Some(kept) = self.lists.remove(&key) {
                total = total.minus(kept.size);
                gone.push(kept);
            }
        }
        gone
    }
}

/// Keeps the skills of a source, so that each run does not read them again.
///
/// All callers share one list. When the answer of the inner source depends on who asks, set [`with_key`](Self::with_key): without it
/// one person would see the skills of another one. A source that says so itself, see [`SkillsSource::is_personal`], is not kept without
/// a key: then each caller asks it.
///
/// Callers with the same key share one request to the inner source. A failure is not kept: the next caller asks again.
///
/// The cache has a limit for all keys together, see [`SkillsCacheLimits`].
pub struct CachingSkillsSource<S> {
    inner: S,
    refresh_interval: Option<Duration>,
    key: Option<Arc<SelectKey>>,
    limits: SkillsCacheLimits,
    clock: Arc<dyn Clock>,
    state: Mutex<State>,
    has_warned: AtomicBool,
}

impl<S: SkillsSource> CachingSkillsSource<S> {
    /// Keeps the first answer of this source for ever.
    pub fn new(inner: S) -> Self {
        Self {
            inner,
            refresh_interval: None,
            key: None,
            limits: SkillsCacheLimits::default(),
            clock: Arc::new(SystemClock),
            state: Mutex::default(),
            has_warned: AtomicBool::new(false),
        }
    }

    /// Asks the source again when the list is as old as this. Zero: it asks each time.
    #[must_use]
    pub fn with_refresh_interval(mut self, interval: Duration) -> Self {
        self.refresh_interval = Some(interval);
        self
    }

    /// Keeps one list for each key, for example for each person or each tenant. Callers with the key `None` share one list, and none for
    /// a source that is [personal](SkillsSource::is_personal).
    ///
    /// A skill of a server can keep the sign-in of the run that found it. All callers with one key then use it, so the key of such a
    /// source is the id of the person. Never use a token as the key. Set also a
    /// [refresh interval](Self::with_refresh_interval) that is shorter than the life of a sign-in.
    #[must_use]
    pub fn with_key(
        mut self,
        key: impl Fn(&SkillsSourceContext) -> Option<String> + Send + Sync + 'static,
    ) -> Self {
        self.key = Some(Arc::new(key));
        self
    }

    /// Sets how much the cache keeps in total.
    #[must_use]
    pub const fn with_limits(mut self, limits: SkillsCacheLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Sets the clock. A test can move it.
    #[must_use]
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    /// The list of a key, when it is not too old.
    fn fresh(&self, key: &Key) -> Option<Skills> {
        let mut state = lock(&self.state);
        let now = state.next();
        let kept = state.lists.get_mut(key)?;
        let age = self.clock.now().saturating_duration_since(kept.stored);
        if self
            .refresh_interval
            .is_some_and(|interval| age >= interval)
        {
            return None;
        }
        kept.used = now;
        // A skill can load its text after it came into the cache.
        kept.size = Size::of(key, &kept.skills);
        let skills = kept.skills.clone();
        let gone = state.trim(key, &self.limits);
        drop(state);
        drop(gone);
        Some(skills)
    }

    fn keep(&self, key: &Key, skills: &Skills) {
        let stored = self.clock.now();
        let mut state = lock(&self.state);
        let kept = Kept {
            stored,
            skills: skills.clone(),
            size: Size::default(),
            used: state.next(),
        };
        let old = state.lists.insert(key.clone(), kept);
        for (key, kept) in &mut state.lists {
            kept.size = Size::of(key, &kept.skills);
        }
        let gone = state.trim(key, &self.limits);
        drop(state);
        drop((old, gone));
    }

    fn turn(&self, key: &Key) -> Turn<'_> {
        let mut state = lock(&self.state);
        let lock = Arc::clone(state.turns.entry(key.clone()).or_default());
        drop(state);
        Turn {
            state: &self.state,
            key: key.clone(),
            lock,
        }
    }

    fn warn_once(&self) {
        if !self.has_warned.swap(true, Ordering::AcqRel) {
            warn!(
                "The skills of a source belong to the person who asks, and the cache has no key for the person. They are not kept."
            );
        }
    }
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Somebody who asks or waits. The last one takes the lock away, so many keys do not fill the memory.
struct Turn<'a> {
    state: &'a Mutex<State>,
    key: Key,
    lock: Arc<tokio::sync::Mutex<()>>,
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let mut state = lock(self.state);
        // One is in the map and one is here. A new caller needs the lock of the map.
        if Arc::strong_count(&self.lock) == 2 {
            state.turns.remove(&self.key);
        }
    }
}

impl<S: SkillsSource> SkillsSource for CachingSkillsSource<S> {
    fn skills<'a>(&'a self, context: &'a SkillsSourceContext) -> BoxFuture<'a, Result<Skills>> {
        Box::pin(async move {
            let key = self.key.as_ref().and_then(|key| key(context));
            if key.is_none() && self.inner.is_personal() {
                self.warn_once();
                return self.inner.skills(context).await;
            }
            if let Some(skills) = self.fresh(&key) {
                return Ok(skills);
            }
            // A caller that goes away here lets the next one in, and nothing is stored.
            let turn = self.turn(&key);
            let _only_one = turn.lock.lock().await;
            if let Some(skills) = self.fresh(&key) {
                return Ok(skills);
            }
            let skills = self.inner.skills(context).await?;
            self.keep(&key, &skills);
            Ok(skills)
        })
    }

    fn is_personal(&self) -> bool {
        self.inner.is_personal()
    }
}
