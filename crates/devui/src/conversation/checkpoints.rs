//! The checkpoints of one conversation.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_workflows::{CheckpointStorage, WorkflowCheckpoint};
use serde_json::{Value, json};

/// The most checkpoints of one conversation. Then the oldest one goes.
const MOST: usize = 1000;

/// Keeps the checkpoints of one conversation in memory. All clones are the same storage.
///
/// The storage of the framework lists the checkpoints of one workflow. The screen wants all of a conversation, without their content.
#[derive(Clone, Default)]
pub struct ConversationCheckpoints(Arc<Mutex<VecDeque<Row>>>);

struct Row {
    id: String,
    workflow: String,
    /// The form for a list.
    item: Value,
    json: String,
    iteration: usize,
    open_requests: usize,
}

impl std::fmt::Debug for ConversationCheckpoints {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let count = self.rows().len();
        f.debug_struct("ConversationCheckpoints")
            .field("count", &count)
            .finish()
    }
}

fn unknown(id: &str) -> Error {
    let text = format!("No checkpoint found with ID {id}");
    Error::new(ErrorKind::WorkflowCheckpoint, text)
}

impl ConversationCheckpoints {
    /// An empty storage.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn rows(&self) -> MutexGuard<'_, VecDeque<Row>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// All checkpoints for the list of the conversation, the oldest one first.
    #[must_use]
    pub fn items(&self) -> Vec<Value> {
        self.rows().iter().map(|row| row.item.clone()).collect()
    }

    /// One checkpoint with all of its content.
    #[must_use]
    pub fn item(&self, checkpoint_id: &str) -> Option<Value> {
        let rows = self.rows();
        let row = rows.iter().find(|row| row.id == checkpoint_id)?;
        let mut item = row.item.clone();
        let full: Value = serde_json::from_str(&row.json).ok()?;
        item.get_mut("metadata")?
            .as_object_mut()?
            .insert("full_checkpoint".to_owned(), full);
        Some(item)
    }

    /// The first checkpoint after this many older ones.
    pub(crate) fn after(&self, count: usize) -> Option<WorkflowCheckpoint> {
        let rows = self.rows();
        rows.get(count)
            .and_then(|row| serde_json::from_str(&row.json).ok())
    }

    /// The state for the list of the sessions.
    #[must_use]
    pub fn summary(&self) -> Value {
        let rows = self.rows();
        let open = rows.back().map_or(0, |row| row.open_requests);
        json!({
            "count": rows.len(),
            "latest_iteration": rows.back().map_or(0, |row| row.iteration),
            "has_pending_hil": open > 0,
            "pending_hil_count": open,
        })
    }

    /// The newest checkpoint of a workflow.
    #[must_use]
    pub fn newest(&self, workflow: &str) -> Option<String> {
        let rows = self.rows();
        let mut newest = rows.iter().rev();
        newest
            .find(|row| row.workflow == workflow)
            .map(|row| row.id.clone())
    }
}

fn show(checkpoint: &WorkflowCheckpoint, size: usize) -> Value {
    let id = &checkpoint.checkpoint_id;
    let open = checkpoint.pending_request_info_events.len();
    json!({
        "id": format!("checkpoint_{id}"),
        "type": "checkpoint",
        "checkpoint_id": id,
        "workflow_id": checkpoint.workflow_name,
        "workflow_name": checkpoint.workflow_name,
        "timestamp": checkpoint.timestamp,
        "status": "completed",
        "metadata": {
            "iteration_count": checkpoint.iteration_count,
            "pending_hil_count": open,
            "has_pending_hil": open > 0,
            "message_count": checkpoint.messages.values().map(Vec::len).sum::<usize>(),
            "size_bytes": size,
            "version": checkpoint.version,
            "graph_signature_hash": checkpoint.graph_signature_hash,
        },
    })
}

impl CheckpointStorage for ConversationCheckpoints {
    fn save<'a>(&'a self, checkpoint: &'a WorkflowCheckpoint) -> BoxFuture<'a, Result<String>> {
        Box::pin(async move {
            let json = serde_json::to_string(checkpoint)?;
            // A value that nobody can read again fails now, and not when the person answers.
            serde_json::from_str::<WorkflowCheckpoint>(&json)?;
            let id = checkpoint.checkpoint_id.clone();
            let row = Row {
                id: id.clone(),
                workflow: checkpoint.workflow_name.clone(),
                item: show(checkpoint, json.len()),
                json,
                iteration: checkpoint.iteration_count,
                open_requests: checkpoint.pending_request_info_events.len(),
            };
            let mut rows = self.rows();
            if let Some(old) = rows.iter_mut().find(|row| row.id == id) {
                *old = row;
            } else {
                rows.push_back(row);
            }
            while rows.len() > MOST {
                rows.pop_front();
            }
            drop(rows);
            Ok(id)
        })
    }

    fn load<'a>(&'a self, checkpoint_id: &'a str) -> BoxFuture<'a, Result<WorkflowCheckpoint>> {
        Box::pin(async move {
            let rows = self.rows();
            let row = rows.iter().find(|row| row.id == checkpoint_id);
            let row = row.ok_or_else(|| unknown(checkpoint_id))?;
            Ok(serde_json::from_str(&row.json)?)
        })
    }

    fn list<'a>(
        &'a self,
        workflow_name: &'a str,
    ) -> BoxFuture<'a, Result<Vec<WorkflowCheckpoint>>> {
        Box::pin(async move {
            let rows = self.rows();
            let rows = rows.iter().filter(|row| row.workflow == workflow_name);
            rows.map(|row| Ok(serde_json::from_str(&row.json)?))
                .collect()
        })
    }

    fn delete<'a>(&'a self, checkpoint_id: &'a str) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            let mut rows = self.rows();
            let before = rows.len();
            rows.retain(|row| row.id != checkpoint_id);
            Ok(rows.len() < before)
        })
    }
}
