//! Keeps the answer of a slow source.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, Clock, SystemClock};

use super::{SkillsSource, SkillsSourceContext};
use crate::Skill;

type Key = Option<String>;
type SelectKey = dyn Fn(&SkillsSourceContext) -> Key + Send + Sync;
type Skills = Vec<Arc<dyn Skill>>;

/// The list of one key.
#[derive(Default)]
struct Slot {
    list: Mutex<Option<(Instant, Skills)>>,
    /// One caller asks the inner source, the others wait here.
    asks: tokio::sync::Mutex<()>,
}

/// Keeps the skills of a source, so that each run does not read them again.
///
/// All callers share one list. When the answer of the inner source depends on who asks, set [`with_key`](Self::with_key): without it
/// one person would see the skills of another one.
///
/// Callers with the same key share one request to the inner source. A failure is not kept: the next caller asks again.
pub struct CachingSkillsSource<S> {
    inner: S,
    refresh_interval: Option<Duration>,
    key: Option<Arc<SelectKey>>,
    clock: Arc<dyn Clock>,
    slots: Mutex<HashMap<Key, Arc<Slot>>>,
}

impl<S: SkillsSource> CachingSkillsSource<S> {
    /// Keeps the first answer of this source for ever.
    pub fn new(inner: S) -> Self {
        Self {
            inner,
            refresh_interval: None,
            key: None,
            clock: Arc::new(SystemClock),
            slots: Mutex::default(),
        }
    }

    /// Asks the source again when the list is as old as this. Zero: it asks each time.
    #[must_use]
    pub fn with_refresh_interval(mut self, interval: Duration) -> Self {
        self.refresh_interval = Some(interval);
        self
    }

    /// Keeps one list for each key, for example for each tenant. Callers with the key `None` share one list. The cache keeps each
    /// key for ever, so use keys of which there are few.
    #[must_use]
    pub fn with_key(
        mut self,
        key: impl Fn(&SkillsSourceContext) -> Option<String> + Send + Sync + 'static,
    ) -> Self {
        self.key = Some(Arc::new(key));
        self
    }

    /// Sets the clock. A test can move it.
    #[must_use]
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    fn slot(&self, context: &SkillsSourceContext) -> Arc<Slot> {
        let key = self.key.as_ref().and_then(|key| key(context));
        let mut slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(slots.entry(key).or_default())
    }

    /// The list of the slot, when it is not too old.
    fn fresh(&self, slot: &Slot) -> Option<Skills> {
        let list = slot.list.lock().unwrap_or_else(PoisonError::into_inner);
        let (stored, skills) = list.as_ref()?;
        let age = self.clock.now().saturating_duration_since(*stored);
        self.refresh_interval
            .is_none_or(|interval| age < interval)
            .then(|| skills.clone())
    }
}

impl<S: SkillsSource> SkillsSource for CachingSkillsSource<S> {
    fn skills<'a>(&'a self, context: &'a SkillsSourceContext) -> BoxFuture<'a, Result<Skills>> {
        Box::pin(async move {
            let slot = self.slot(context);
            if let Some(skills) = self.fresh(&slot) {
                return Ok(skills);
            }
            // A caller that goes away here lets the next one in, and nothing is stored.
            let _turn = slot.asks.lock().await;
            if let Some(skills) = self.fresh(&slot) {
                return Ok(skills);
            }
            let skills = self.inner.skills(context).await?;
            let mut list = slot.list.lock().unwrap_or_else(PoisonError::into_inner);
            *list = Some((self.clock.now(), skills.clone()));
            Ok(skills)
        })
    }
}
