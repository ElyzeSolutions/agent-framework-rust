//! An answer that the server keeps for its owner.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::StopToken;
use agent_framework_core::types::JsonMap;
use agent_framework_hosting::{Journal, StopAtDrop, json_bytes};
use serde_json::Value;

use crate::responses::ResponseEvent;

/// An answer in the shelf. When it goes away, nobody can read it any more, so its run stops.
#[derive(Debug)]
pub(super) struct Kept {
    /// The name of the agent that answered.
    pub(super) agent: String,
    pub(super) record: Arc<Record>,
    /// The input, as items.
    pub(super) input: Vec<Value>,
    /// The bytes of the input.
    input_bytes: usize,
    pub(super) stop: StopToken,
    _stop: StopAtDrop,
}

impl Kept {
    pub(super) fn new(
        agent: String,
        record: Arc<Record>,
        input: Vec<Value>,
        input_bytes: usize,
        stop: StopToken,
    ) -> Self {
        let at_drop = StopAtDrop(stop.clone());
        Self {
            agent,
            record,
            input,
            input_bytes,
            stop,
            _stop: at_drop,
        }
    }

    /// The bytes of the input, the answer and its events.
    pub(super) fn bytes(&self) -> usize {
        self.input_bytes.saturating_add(self.record.bytes())
    }
}

/// The answer as far as it is, and its events.
#[derive(Debug)]
pub(super) struct Record {
    answer: Mutex<JsonMap>,
    /// Only an answer in the background has one.
    pub(super) journal: Option<Journal<ResponseEvent>>,
    /// The bytes of the answer and its events when they were measured.
    bytes: AtomicUsize,
}

/// The size of a value of the API. One without a JSON form would be too large for each store, and a [`Value`] always has one.
pub(super) fn size_of(value: &(impl serde::Serialize + ?Sized)) -> usize {
    json_bytes(value).unwrap_or(usize::MAX)
}

impl Record {
    pub(super) fn new(answer: JsonMap, journal: Option<Journal<ResponseEvent>>) -> Self {
        Self {
            answer: Mutex::new(answer),
            journal,
            bytes: AtomicUsize::new(0),
        }
    }

    /// Measures the answer. An answer that runs never makes room, so it needs this only at its end.
    pub(super) fn measure(&self) {
        let events = self.journal.as_ref().map_or(0, Journal::size);
        let bytes = size_of(&*self.lock()).saturating_add(events);
        self.bytes.store(bytes, Ordering::Relaxed);
    }

    pub(super) fn bytes(&self) -> usize {
        self.bytes.load(Ordering::Relaxed)
    }

    fn lock(&self) -> MutexGuard<'_, JsonMap> {
        self.answer.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn answer(&self) -> Value {
        Value::Object(self.lock().clone())
    }

    /// Whether the answer still grows.
    pub(super) fn is_running(&self) -> bool {
        let journal = self.journal.as_ref();
        journal.is_some_and(|journal| !journal.has_ended())
    }

    /// Changes the answer as the events say it, and then gives the events to the readers.
    pub(super) fn note(&self, events: Vec<ResponseEvent>) {
        let Some(journal) = &self.journal else {
            return;
        };
        for event in events {
            let data = event.data();
            if let Some(Value::Object(answer)) = data.get("response") {
                self.lock().clone_from(answer);
            } else if let (Some(item), Some(place)) = (data.get("item"), data.get("output_index")) {
                let place = place.as_u64().and_then(|place| usize::try_from(place).ok());
                if let (Some(Value::Array(items)), Some(place)) =
                    (self.lock().get_mut("output"), place)
                {
                    match items.get_mut(place) {
                        Some(old) => old.clone_from(item),
                        None => items.push(item.clone()),
                    }
                }
            }
            let (size, is_last) = (data.to_string().len(), event.is_last());
            journal.write(event, size);
            if is_last {
                journal.end();
            }
        }
    }
}

/// Ends the events of an answer whose task goes away before its last event, so that no reader waits for ever. A run that fails or
/// panics has a last event.
#[must_use = "the answer ends when this value is dropped"]
pub(super) struct EndAtDrop(pub(super) Arc<Record>);

impl Drop for EndAtDrop {
    fn drop(&mut self) {
        let Some(journal) = self
            .0
            .journal
            .as_ref()
            .filter(|journal| !journal.has_ended())
        else {
            return;
        };
        let mut answer = self.0.lock();
        answer.insert("status".to_owned(), Value::from("failed"));
        answer.insert(
            "error".to_owned(),
            serde_json::json!({
                "code": "server_error",
                "message": agent_framework_hosting::HostError::INTERNAL,
            }),
        );
        drop(answer);
        journal.end();
    }
}
