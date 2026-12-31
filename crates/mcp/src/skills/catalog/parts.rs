//! One list for each key, with a limit for their number and their age.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use agent_framework_core::types::Result;

use super::Setup;
use super::list::List;
use crate::error::wrong_setting;

/// How many parts the cache of a [`McpSkillCatalog`](super::McpSkillCatalog) has, one for each key, and how long they stay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogParts {
    /// The most parts. A new key takes the place of the ones that nobody used for the longest time. Zero: the cache keeps nothing.
    /// `None`: no limit. The default is 100.
    pub max: Option<usize>,
    /// A part goes away when nobody used it for this time.
    pub idle: Option<Duration>,
    /// A part goes away this long after it was made, also when it is in use.
    pub age: Option<Duration>,
}

impl Default for CatalogParts {
    fn default() -> Self {
        Self {
            max: Some(100),
            idle: None,
            age: None,
        }
    }
}

impl CatalogParts {
    pub(super) fn check(&self) -> Result<()> {
        if self.idle.is_some_and(|time| time.is_zero()) {
            return Err(wrong_setting("idle must be positive."));
        }
        if self.age.is_some_and(|time| time.is_zero()) {
            return Err(wrong_setting("age must be positive."));
        }
        Ok(())
    }
}

struct Part {
    list: Arc<List>,
    made: Instant,
    used: Instant,
}

#[derive(Default)]
pub(super) struct Parts {
    pub(super) limits: CatalogParts,
    parts: Mutex<HashMap<String, Part>>,
}

impl Parts {
    /// The list of a key. A caller that uses a part keeps it, also when the cache lets it go.
    pub(super) fn list(&self, key: &str, setup: &Arc<Setup>) -> Arc<List> {
        let now = setup.clock.now();
        let mut parts = self.parts.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(part) = parts.get_mut(key).filter(|part| self.lives(part, now)) {
            part.used = now;
            return Arc::clone(&part.list);
        }
        parts.remove(key);
        let list = Arc::new(List::new(setup, true));
        if self.limits.max == Some(0) {
            return list;
        }
        self.make_room(&mut parts, now);
        let part = Part {
            list: Arc::clone(&list),
            made: now,
            used: now,
        };
        parts.insert(key.to_owned(), part);
        list
    }

    fn lives(&self, part: &Part, now: Instant) -> bool {
        let is_young = |since: Instant, limit: Option<Duration>| {
            limit.is_none_or(|limit| now.saturating_duration_since(since) < limit)
        };
        is_young(part.used, self.limits.idle) && is_young(part.made, self.limits.age)
    }

    /// Looks at all parts only when the map is full, so many new keys do not cost a search each.
    fn make_room(&self, parts: &mut HashMap<String, Part>, now: Instant) {
        let is_full = self.limits.max.is_some_and(|max| parts.len() >= max);
        if !is_full && parts.len() < parts.capacity() {
            return;
        }
        parts.retain(|_, part| self.lives(part, now));
        let Some(max) = self.limits.max.filter(|max| parts.len() >= *max) else {
            return;
        };
        // One of twenty goes at once, for the same reason.
        let surplus = parts.len() - max + (max / 20).max(1);
        let mut by_use: Vec<_> = parts.iter().map(|(key, part)| (part.used, key)).collect();
        by_use.sort();
        let oldest = by_use.into_iter().take(surplus);
        let oldest: Vec<_> = oldest.map(|(_, key)| key.clone()).collect();
        for key in oldest {
            parts.remove(&key);
        }
    }
}
