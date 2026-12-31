//! The answers that this process knows: the ones that run now, and finished ones whose events can be read again.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use agent_framework_core::StopToken;
use agent_framework_core::types::JsonMap;
use agent_framework_hosting::{Journal, Shelf, ShelfLimits};
use serde_json::Value;
use tokio::sync::watch;

use super::exchange::Mode;
use crate::answer::{Answer, Items};

/// How long the events of a finished answer stay.
const KEPT: Duration = Duration::from_mins(10);
/// How many finished answers keep their events.
const MOST_KEPT: usize = 128;
/// How many bytes of events one answer keeps.
const EVENTS: usize = 8 * 1024 * 1024;

/// The user and the id of an answer. The user is a part of the key, so an id of another person finds nothing.
type Key = (Option<Arc<str>>, Arc<str>);

/// One answer in this process.
#[derive(Debug)]
pub(crate) struct Record {
    pub(crate) mode: Mode,
    /// Stops the run because the caller wants it.
    pub(crate) stop: StopToken,
    /// The events, when somebody can read them again.
    pub(crate) events: Option<Journal<String>>,
    seen: Mutex<Option<Seen>>,
    is_done: watch::Sender<bool>,
}

/// The answer as a reader sees it now.
#[derive(Debug)]
struct Seen {
    /// Everything except the output.
    object: JsonMap,
    items: Items,
}

impl Record {
    pub(crate) fn new(mode: Mode, stop: StopToken) -> Self {
        Self {
            mode,
            stop,
            events: mode.can_replay().then(|| Journal::new(EVENTS)),
            seen: Mutex::new(None),
            is_done: watch::Sender::new(false),
        }
    }

    fn seen(&self) -> MutexGuard<'_, Option<Seen>> {
        self.seen.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Shows the state of the answer from now on. Its items show themselves.
    pub(super) fn show(&self, answer: &Answer) {
        *self.seen() = Some(Seen {
            object: answer.object().clone(),
            items: answer.items().clone(),
        });
    }

    /// The answer for the caller. `None`: it did not start yet.
    pub(super) fn public(&self) -> Option<Value> {
        let seen = self.seen();
        let seen = seen.as_ref()?;
        let mut object = seen.object.clone();
        object.insert("output".to_owned(), Value::Array(seen.items.public()));
        Some(Value::Object(object))
    }

    pub(super) fn is_done(&self) -> bool {
        *self.is_done.borrow()
    }

    /// Waits until the answer is saved.
    pub(super) async fn done(&self) {
        let mut done = self.is_done.subscribe();
        // It fails only without a sender, and there is one in `self`.
        let _ = done.wait_for(|is_done| *is_done).await;
    }
}

/// All answers of this process.
#[derive(Debug)]
pub(crate) struct Records {
    running: Mutex<HashMap<Key, Arc<Record>>>,
    finished: Shelf<Key, Arc<Record>>,
}

impl Default for Records {
    fn default() -> Self {
        Self {
            running: Mutex::default(),
            finished: Shelf::new(ShelfLimits {
                entries: MOST_KEPT,
                idle: Some(KEPT),
            }),
        }
    }
}

impl Records {
    fn running(&self) -> MutexGuard<'_, HashMap<Key, Arc<Record>>> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn get(&self, user: Option<&Arc<str>>, id: &str) -> Option<Arc<Record>> {
        let key = (user.cloned(), Arc::from(id));
        let running = self.running().get(&key).cloned();
        running.or_else(|| self.finished.get(&key))
    }

    /// Takes the id for a new answer. `None`: somebody has it already.
    pub(super) fn reserve(
        self: &Arc<Self>,
        user: Option<&Arc<str>>,
        id: &Arc<str>,
        record: Arc<Record>,
    ) -> Option<Place> {
        let key = (user.cloned(), Arc::clone(id));
        let mut running = self.running();
        if running.contains_key(&key) || self.finished.get(&key).is_some() {
            return None;
        }
        running.insert(key.clone(), Arc::clone(&record));
        drop(running);
        Some(Place {
            records: Arc::clone(self),
            key,
            record,
        })
    }

    pub(super) fn forget(&self, user: Option<&Arc<str>>, id: &str) {
        self.finished.remove(&(user.cloned(), Arc::from(id)));
    }
}

/// The place of an answer that runs. At its end the answer is only in the store, and its events stay for a while.
#[derive(Debug)]
#[must_use = "the drop gives the place back"]
pub(crate) struct Place {
    records: Arc<Records>,
    key: Key,
    pub(super) record: Arc<Record>,
}

impl Place {
    /// Keeps the finished answer in this process, because the store does not have its end.
    pub(super) fn keep(&self) {
        let record = Arc::clone(&self.record);
        self.records.finished.put(self.key.clone(), record);
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        if let Some(events) = &self.record.events {
            events.end();
            self.keep();
        }
        self.records.running().remove(&self.key);
        self.record.is_done.send_replace(true);
    }
}
