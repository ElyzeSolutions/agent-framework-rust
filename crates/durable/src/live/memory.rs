//! Live text inside of one process.

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::Result;
use tokio::sync::Notify;

use super::{LiveChannel, LiveEvent, LiveKind, LivePage};
use crate::invalid;
use crate::journal::TurnKey;

/// A turn goes away this long after its last event.
const KEEP: Duration = Duration::from_hours(1);
/// A reader without a new event waits so long.
const WAIT: Duration = Duration::from_secs(1);
/// The most events that a reader gets at once.
const PAGE: usize = 256;

/// Live text inside of this process, for tests and for a program that is worker and server at the same time.
///
/// It has the last 10,000 events of a turn, and forgets a turn one hour after its last event.
pub struct MemoryLive {
    turns: Mutex<HashMap<TurnKey, Turn>>,
    news: Notify,
    limit: usize,
}

struct Turn {
    /// The number of an event is its place among all events of the turn, from 1.
    events: VecDeque<(u64, LiveEvent)>,
    last: u64,
    is_stopped: bool,
    changed: Instant,
}

impl Default for MemoryLive {
    fn default() -> Self {
        Self {
            turns: Mutex::default(),
            news: Notify::new(),
            limit: 10_000,
        }
    }
}

impl MemoryLive {
    /// A store without a turn.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Keeps only this many events of a turn, and at least one. The oldest go first.
    #[must_use]
    pub fn with_limit(mut self, events: usize) -> Self {
        self.limit = events.max(1);
        self
    }

    fn turns(&self) -> MutexGuard<'_, HashMap<TurnKey, Turn>> {
        self.turns.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change(&self, key: &TurnKey, change: impl FnOnce(&mut Turn)) {
        let mut turns = self.turns();
        let now = Instant::now();
        // Only a new turn makes the list longer, so only then somebody must look for old ones.
        if !turns.contains_key(key) {
            turns.retain(|_, turn| now.duration_since(turn.changed) < KEEP);
        }
        let turn = turns.entry(key.clone()).or_insert_with(|| Turn {
            events: VecDeque::new(),
            last: 0,
            is_stopped: false,
            changed: now,
        });
        turn.changed = now;
        change(turn);
    }

    fn page(&self, key: &TurnKey, after: u64) -> LivePage {
        let turns = self.turns();
        let Some(turn) = turns.get(key) else {
            return Vec::new();
        };
        let first = turn.events.front().map_or(0, |(number, _)| *number);
        let gone = first.saturating_sub(1);
        let mut page = Vec::new();
        if after < gone
            && let Some((_, next)) = turn.events.front()
        {
            let missing = LiveEvent::new(next.run.as_str(), LiveKind::Missing);
            let missing = missing.with_order(next.order);
            page.push((gone.to_string(), missing));
        }
        let skip = usize::try_from(after.saturating_sub(gone)).unwrap_or(usize::MAX);
        let rest = turn.events.iter().skip(skip).take(PAGE);
        page.extend(rest.map(|(number, event)| (number.to_string(), event.clone())));
        page
    }
}

fn ready<T: Send + 'static>(value: T) -> BoxFuture<'static, Result<T>> {
    Box::pin(std::future::ready(Ok(value)))
}

impl LiveChannel for MemoryLive {
    fn push<'a>(&'a self, turn: &'a TurnKey, events: Vec<LiveEvent>) -> BoxFuture<'a, Result<()>> {
        self.change(turn, |turn| {
            for event in events {
                turn.last += 1;
                turn.events.push_back((turn.last, event));
            }
            let old = turn.events.len().saturating_sub(self.limit);
            turn.events.drain(..old);
        });
        self.news.notify_waiters();
        ready(())
    }

    fn read<'a>(
        &'a self,
        turn: &'a TurnKey,
        after: Option<&'a str>,
    ) -> BoxFuture<'a, Result<LivePage>> {
        Box::pin(async move {
            let after = after.map_or(Ok(0), str::parse);
            let after = after.map_err(|_| invalid("This is no cursor of the live text."))?;
            let mut news = std::pin::pin!(self.news.notified());
            // An event between the look and the wait must wake this reader.
            news.as_mut().enable();
            let end = tokio::time::Instant::now() + WAIT;
            loop {
                let page = self.page(turn, after);
                if !page.is_empty() {
                    return Ok(page);
                }
                if tokio::time::timeout_at(end, news.as_mut()).await.is_err() {
                    return Ok(page);
                }
                news.set(self.news.notified());
                news.as_mut().enable();
            }
        })
    }

    fn stop<'a>(&'a self, turn: &'a TurnKey) -> BoxFuture<'a, Result<()>> {
        self.change(turn, |turn| turn.is_stopped = true);
        ready(())
    }

    fn is_stopped<'a>(&'a self, turn: &'a TurnKey) -> BoxFuture<'a, Result<bool>> {
        ready(self.turns().get(turn).is_some_and(|turn| turn.is_stopped))
    }
}

impl fmt::Debug for MemoryLive {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MemoryLive")
            .field("turns", &self.turns().len())
            .field("limit", &self.limit)
            .finish_non_exhaustive()
    }
}
