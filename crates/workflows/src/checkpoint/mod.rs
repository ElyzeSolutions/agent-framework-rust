//! Checkpoints: a workflow between two rounds, as plain JSON.

mod file;
mod memory;
pub(crate) mod time;

use std::collections::{BTreeMap, HashSet};
use std::fmt;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub use file::FileCheckpointStorage;
pub use memory::InMemoryCheckpointStorage;

use crate::{RequestInfo, WorkflowMessage};

/// Everything that a workflow needs to go on, also in another process.
///
/// It is plain JSON. It names no code: reading a checkpoint runs nothing and loads nothing. Each executor reads only the types that
/// its author chose.
#[derive(Clone, Serialize, Deserialize)]
#[non_exhaustive]
pub struct WorkflowCheckpoint {
    /// The name of the workflow.
    pub workflow_name: String,
    /// The fingerprint of its graph, see [`Workflow::signature_hash`](crate::Workflow::signature_hash).
    pub graph_signature_hash: String,
    /// The id of the checkpoint.
    #[serde(default = "new_id")]
    pub checkpoint_id: String,
    /// The checkpoint before this one.
    #[serde(default)]
    pub previous_checkpoint_id: Option<String>,
    /// The time, in UTC and ISO 8601.
    #[serde(default = "time::now")]
    pub timestamp: String,
    /// The messages that wait for the next round, for each source.
    #[serde(default)]
    pub messages: BTreeMap<String, Vec<WorkflowMessage>>,
    /// The shared state, with the states of the executors and the collected messages of each fan-in.
    #[serde(default)]
    pub state: JsonMap,
    /// The open requests to the outside, for each id.
    #[serde(default)]
    pub pending_request_info_events: BTreeMap<String, RequestInfo>,
    /// The number of finished rounds.
    #[serde(default)]
    pub iteration_count: usize,
    /// Facts of the program that saves it.
    #[serde(default)]
    pub metadata: JsonMap,
    /// The version of this form.
    #[serde(default = "version")]
    pub version: String,
}

pub(crate) fn checkpoint_error(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::WorkflowCheckpoint, message)
}

fn new_id() -> String {
    Uuid::new_v4().to_string()
}

fn version() -> String {
    "1.0".to_owned()
}

impl WorkflowCheckpoint {
    /// An empty checkpoint with a new id and the time of now.
    pub fn new(workflow_name: impl Into<String>, graph_signature_hash: impl Into<String>) -> Self {
        Self {
            workflow_name: workflow_name.into(),
            graph_signature_hash: graph_signature_hash.into(),
            checkpoint_id: new_id(),
            previous_checkpoint_id: None,
            timestamp: time::now(),
            messages: BTreeMap::new(),
            state: JsonMap::new(),
            pending_request_info_events: BTreeMap::new(),
            iteration_count: 0,
            metadata: JsonMap::new(),
            version: version(),
        }
    }
}

/// The state and the facts can hold everything, so only their names are shown.
impl fmt::Debug for WorkflowCheckpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WorkflowCheckpoint")
            .field("workflow_name", &self.workflow_name)
            .field("graph_signature_hash", &self.graph_signature_hash)
            .field("checkpoint_id", &self.checkpoint_id)
            .field("previous_checkpoint_id", &self.previous_checkpoint_id)
            .field("timestamp", &self.timestamp)
            .field("messages", &self.messages)
            .field("state", &self.state.keys().collect::<Vec<_>>())
            .field("requests", &self.pending_request_info_events)
            .field("iteration_count", &self.iteration_count)
            .field("metadata", &self.metadata.keys().collect::<Vec<_>>())
            .field("version", &self.version)
            .finish()
    }
}

/// Where checkpoints live.
///
/// A storage takes and gives copies: a later change of a checkpoint does not change the saved one. It must save [`WorkflowCheckpoint`]
/// as it is, and it needs no knowledge of the types in it.
pub trait CheckpointStorage: Send + Sync {
    /// Saves a checkpoint under its id and gives the id. A checkpoint with the same id is replaced.
    fn save<'a>(&'a self, checkpoint: &'a WorkflowCheckpoint) -> BoxFuture<'a, Result<String>>;

    /// Reads a checkpoint. An unknown id is an error of the kind `WorkflowCheckpoint`.
    fn load<'a>(&'a self, checkpoint_id: &'a str) -> BoxFuture<'a, Result<WorkflowCheckpoint>>;

    /// All checkpoints of a workflow.
    fn list<'a>(&'a self, workflow_name: &'a str)
    -> BoxFuture<'a, Result<Vec<WorkflowCheckpoint>>>;

    /// Deletes a checkpoint. False when there is none.
    fn delete<'a>(&'a self, checkpoint_id: &'a str) -> BoxFuture<'a, Result<bool>>;

    /// The newest checkpoint of a workflow, see [`latest_checkpoint`].
    fn latest<'a>(
        &'a self,
        workflow_name: &'a str,
    ) -> BoxFuture<'a, Result<Option<WorkflowCheckpoint>>> {
        Box::pin(async move { Ok(latest_checkpoint(self.list(workflow_name).await?)) })
    }

    /// The ids of all checkpoints of a workflow.
    fn list_ids<'a>(&'a self, workflow_name: &'a str) -> BoxFuture<'a, Result<Vec<String>>> {
        Box::pin(async move {
            let all = self.list(workflow_name).await?;
            Ok(all.into_iter().map(|one| one.checkpoint_id).collect())
        })
    }
}

/// The newest one of several checkpoints.
///
/// Two checkpoints can have the same time. Then the one that no other one follows is newer, and then the one with the higher id.
#[must_use]
pub fn latest_checkpoint(checkpoints: Vec<WorkflowCheckpoint>) -> Option<WorkflowCheckpoint> {
    let time = |one: &WorkflowCheckpoint| time::parse(&one.timestamp);
    let newest = checkpoints.iter().map(time).max()?;
    let newest: Vec<WorkflowCheckpoint> = checkpoints
        .into_iter()
        .filter(|one| time(one) == newest)
        .collect();
    let followed: HashSet<String> = newest
        .iter()
        .filter_map(|one| one.previous_checkpoint_id.clone())
        .collect();
    let rank = |one: &WorkflowCheckpoint| {
        let last = !followed.contains(&one.checkpoint_id);
        (last, one.checkpoint_id.clone())
    };
    newest.into_iter().max_by_key(rank)
}
