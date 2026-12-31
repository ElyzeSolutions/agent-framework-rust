//! Checkpoints in the memory of the process.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, Result};

use super::{CheckpointStorage, WorkflowCheckpoint, checkpoint_error};

/// Keeps checkpoints until the process ends. It is for tests and for short work. All clones are the same storage.
///
/// It keeps the JSON text of each checkpoint. So a value that has no JSON form fails here too, not first in production.
/// It lists the checkpoints in the order of their first save.
#[derive(Debug, Clone, Default)]
pub struct InMemoryCheckpointStorage(Arc<Mutex<Shelf>>);

#[derive(Debug, Default)]
struct Shelf {
    /// The place of each id. Places grow with each new checkpoint.
    places: HashMap<String, usize>,
    saved: BTreeMap<usize, Saved>,
    next: usize,
}

#[derive(Debug)]
struct Saved {
    workflow_name: String,
    json: String,
}

impl InMemoryCheckpointStorage {
    /// An empty storage.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, Shelf> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub(super) fn not_found(checkpoint_id: &str) -> Error {
    checkpoint_error(format!("No checkpoint found with ID {checkpoint_id}"))
}

pub(super) fn cannot_encode(error: serde_json::Error) -> Error {
    checkpoint_error(format!("The checkpoint cannot be encoded: {error}")).with_source(error)
}

impl CheckpointStorage for InMemoryCheckpointStorage {
    fn save<'a>(&'a self, checkpoint: &'a WorkflowCheckpoint) -> BoxFuture<'a, Result<String>> {
        Box::pin(async move {
            let saved = Saved {
                workflow_name: checkpoint.workflow_name.clone(),
                json: serde_json::to_string(checkpoint).map_err(cannot_encode)?,
            };
            let id = checkpoint.checkpoint_id.clone();
            let mut shelf = self.lock();
            let next = shelf.next;
            let place = *shelf.places.entry(id.clone()).or_insert(next);
            shelf.next += 1;
            shelf.saved.insert(place, saved);
            drop(shelf);
            Ok(id)
        })
    }

    fn load<'a>(&'a self, checkpoint_id: &'a str) -> BoxFuture<'a, Result<WorkflowCheckpoint>> {
        Box::pin(async move {
            let shelf = self.lock();
            let place = shelf.places.get(checkpoint_id);
            let saved = place
                .and_then(|place| shelf.saved.get(place))
                .ok_or_else(|| not_found(checkpoint_id))?;
            Ok(serde_json::from_str(&saved.json)?)
        })
    }

    fn list<'a>(
        &'a self,
        workflow_name: &'a str,
    ) -> BoxFuture<'a, Result<Vec<WorkflowCheckpoint>>> {
        Box::pin(async move {
            self.lock()
                .saved
                .values()
                .filter(|saved| saved.workflow_name == workflow_name)
                .map(|saved| Ok(serde_json::from_str(&saved.json)?))
                .collect()
        })
    }

    fn delete<'a>(&'a self, checkpoint_id: &'a str) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            let mut shelf = self.lock();
            let place = shelf.places.remove(checkpoint_id);
            Ok(place.is_some_and(|place| shelf.saved.remove(&place).is_some()))
        })
    }
}
