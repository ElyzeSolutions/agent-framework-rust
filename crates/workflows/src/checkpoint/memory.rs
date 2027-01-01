//! Checkpoints in the memory of the process.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, Result};

use super::{CheckpointStorage, WorkflowCheckpoint, checkpoint_error};

/// Keeps checkpoints until the process ends. It is for tests and for short work. All clones are the same storage.
///
/// It keeps the JSON text of each checkpoint. So a value that has no JSON form fails here too, not first in production.
/// It lists the checkpoints in the order of their first save.
#[derive(Clone, Default)]
pub struct InMemoryCheckpointStorage(Arc<Mutex<Shelf>>);

#[derive(Default)]
struct Shelf {
    /// The place of each id. Places grow with each new checkpoint.
    places: HashMap<String, usize>,
    saved: BTreeMap<usize, Saved>,
    next: usize,
    bytes: usize,
}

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

    /// The bytes of the JSON texts of all checkpoints together.
    #[must_use]
    pub fn bytes(&self) -> usize {
        self.lock().bytes
    }

    fn lock(&self) -> MutexGuard<'_, Shelf> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A checkpoint holds the words of persons, so only the number is shown.
impl fmt::Debug for InMemoryCheckpointStorage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InMemoryCheckpointStorage")
            .field("checkpoints", &self.lock().saved.len())
            .finish()
    }
}

pub(super) fn not_found(checkpoint_id: &str) -> Error {
    checkpoint_error(format!("No checkpoint found with ID {checkpoint_id}"))
}

/// The number of lists and objects inside of each other that `serde_json` still reads.
const DEEPEST: usize = 127;

/// The JSON text of a checkpoint. A text that nobody could read again is refused now, and not when a workflow needs it.
pub(super) fn encode(checkpoint: &WorkflowCheckpoint) -> Result<String> {
    let json = serde_json::to_string_pretty(checkpoint).map_err(|error| {
        checkpoint_error(format!("The checkpoint cannot be encoded: {error}")).with_source(error)
    })?;
    if depth(&json) > DEEPEST {
        return Err(checkpoint_error(format!(
            "The checkpoint cannot be encoded: a value has more than {DEEPEST} lists and objects inside of each other."
        )));
    }
    Ok(json)
}

/// How many lists and objects of a correct JSON text are inside of each other.
fn depth(json: &str) -> usize {
    let (mut depth, mut deepest) = (0_usize, 0);
    let (mut in_text, mut escaped) = (false, false);
    for byte in json.bytes() {
        match byte {
            _ if escaped => escaped = false,
            b'\\' if in_text => escaped = true,
            b'"' => in_text = !in_text,
            _ if in_text => {}
            b'[' | b'{' => {
                depth += 1;
                deepest = deepest.max(depth);
            }
            b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    deepest
}

impl CheckpointStorage for InMemoryCheckpointStorage {
    fn save<'a>(&'a self, checkpoint: &'a WorkflowCheckpoint) -> BoxFuture<'a, Result<String>> {
        Box::pin(async move {
            let saved = Saved {
                workflow_name: checkpoint.workflow_name.clone(),
                json: encode(checkpoint)?,
            };
            let id = checkpoint.checkpoint_id.clone();
            let mut shelf = self.lock();
            let next = shelf.next;
            let place = *shelf.places.entry(id.clone()).or_insert(next);
            shelf.next += 1;
            shelf.bytes += saved.json.len();
            if let Some(before) = shelf.saved.insert(place, saved) {
                shelf.bytes -= before.json.len();
            }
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
            let saved = place.and_then(|place| shelf.saved.remove(&place));
            shelf.bytes -= saved.as_ref().map_or(0, |saved| saved.json.len());
            Ok(saved.is_some())
        })
    }
}
