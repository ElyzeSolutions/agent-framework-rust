//! What a workflow keeps between its runs, and how it becomes a checkpoint and comes back.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use agent_framework_core::telemetry::log_text;
use agent_framework_core::types::{Error, JsonMap, Result};
use serde_json::Value;
use tracing::{info, warn};

use super::join::Waiting;
use super::restore::{EDGE_STATE, EXECUTOR_STATE, SETTLED};
use super::{EdgeRunner, RunnerContext};
use crate::checkpoint::checkpoint_error;
use crate::run::SESSION;
use crate::{CheckpointStorage, Executor, RunState, Workflow, WorkflowCheckpoint, WorkflowGraph};

/// The runner of one workflow.
pub(crate) struct Engine {
    pub(super) edges: Vec<EdgeRunner>,
    /// The places in `edges` for each source.
    pub(super) by_source: HashMap<String, Vec<usize>>,
    pub(super) max_iterations: usize,
    /// The workflows inside of executors.
    pub(super) inner: Vec<Workflow>,
    progress: Mutex<Progress>,
}

#[derive(Debug, Clone)]
pub(crate) struct Progress {
    pub(crate) running: bool,
    /// The workflow did run or took a checkpoint, so its executors can hold something.
    pub(crate) worked: bool,
    /// An agent works with the workflow, also between its runs.
    pub(crate) held: bool,
    pub(crate) status: RunState,
    pub(crate) iteration: usize,
    /// The checkpoint that the next one follows.
    pub(crate) last_checkpoint: Option<String>,
    /// The last checkpoint before this run began.
    pub(crate) baseline: Option<String>,
    /// The session of an agent that got the open questions.
    pub(crate) owner: Option<String>,
    /// The checkpoint that this run restored.
    pub(crate) restored: Option<String>,
}

impl Engine {
    pub(crate) fn new(graph: &WorkflowGraph, max_iterations: usize) -> Result<Self> {
        let edges = graph
            .groups()
            .iter()
            .map(|group| EdgeRunner::new(group.clone(), graph))
            .collect::<Result<Vec<_>>>()?;
        let mut by_source: HashMap<String, Vec<usize>> = HashMap::new();
        for (place, edge) in edges.iter().enumerate() {
            for source in edge.group().source_ids() {
                by_source.entry(source.to_owned()).or_default().push(place);
            }
        }
        let inner = graph.executors().iter().filter_map(Executor::workflow);
        Ok(Self {
            edges,
            by_source,
            max_iterations,
            inner: inner.cloned().collect(),
            progress: Mutex::new(Progress {
                running: false,
                worked: false,
                held: false,
                status: RunState::Idle,
                iteration: 0,
                last_checkpoint: None,
                baseline: None,
                owner: None,
                restored: None,
            }),
        })
    }

    pub(crate) fn progress(&self) -> MutexGuard<'_, Progress> {
        self.progress.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The complete workflow as a checkpoint.
    pub(crate) async fn capture(
        &self,
        name: &str,
        graph: &WorkflowGraph,
        signature: &str,
        context: &RunnerContext,
    ) -> Result<WorkflowCheckpoint> {
        let mut executors = JsonMap::new();
        for executor in graph.executors() {
            let saved = executor.save_state().await.map_err(|error| {
                let text = format!("Executor {} failed to save its state", executor.id());
                checkpoint_error(text).with_source(error)
            })?;
            if let Some(saved) = saved {
                executors.insert(executor.id().to_owned(), Value::Object(saved));
            }
        }
        let (mut edges, mut settled) = (JsonMap::new(), JsonMap::new());
        for edge in &self.edges {
            // With no message in flight, a restore finds this out alone.
            let is_under_way = context.board.has_messages();
            if let Some(counts) = edge.join().settled().filter(|_| is_under_way) {
                settled.insert(edge.key(), counts);
            }
            if let Some(saved) = edge.save()? {
                edges.insert(edge.key(), saved);
            }
        }
        let mut state = context.state().export();
        for (key, values) in [(EXECUTOR_STATE, executors), (EDGE_STATE, edges)] {
            // A value of a handler under such a name would break the restore.
            state.remove(key);
            if !values.is_empty() {
                state.insert(key.to_owned(), Value::Object(values));
            }
        }
        let mut checkpoint = WorkflowCheckpoint::new(name, signature);
        checkpoint.state = state;
        checkpoint.put_messages(context.board.messages());
        if !settled.is_empty() {
            let settled = Value::Object(settled);
            checkpoint.metadata.insert(SETTLED.to_owned(), settled);
        }
        for request in context.requests() {
            let id = request.request_id.clone();
            checkpoint.pending_request_info_events.insert(id, request);
        }
        let progress = self.progress();
        checkpoint.iteration_count = progress.iteration;
        if let Some(owner) = &progress.owner {
            let owner = owner.as_str().into();
            checkpoint.metadata.insert(SESSION.to_owned(), owner);
        }
        drop(progress);
        Ok(checkpoint)
    }

    /// Saves a checkpoint. A failure does not fail the run: the next checkpoint then follows the last good one.
    pub(crate) async fn save(
        &self,
        name: &str,
        graph: &WorkflowGraph,
        signature: &str,
        context: &RunnerContext,
        storage: &dyn CheckpointStorage,
    ) {
        let result = async {
            let mut checkpoint = self.capture(name, graph, signature, context).await?;
            checkpoint.previous_checkpoint_id = self.progress().last_checkpoint.clone();
            let id = checkpoint.checkpoint_id.clone();
            storage.save(&checkpoint).await?;
            Ok::<_, Error>(id)
        };
        match result.await {
            Ok(id) => {
                info!("Created checkpoint {id}");
                self.progress().last_checkpoint = Some(id);
            }
            Err(error) => {
                let progress = self.progress();
                // Safe in a log: `last_checkpoint` is an id.
                warn!(
                    "Failed to create checkpoint at iteration {}: {}. The run goes on. The next checkpoint follows the last \
                     good one: {:?}",
                    progress.iteration,
                    log_text(&error),
                    progress.last_checkpoint
                );
            }
        }
    }

    /// Forgets the messages that wait for others before they go on together.
    pub(crate) fn empty_joins(&self) {
        for edge in &self.edges {
            edge.join().replace(Waiting::new(), Waiting::new());
        }
    }

    /// Remembers what waits in the joins when no work is under way. A run that fails brings them back to this.
    pub(crate) fn settle_joins(&self, context: &RunnerContext) {
        // With messages in flight an earlier run goes on, and it can still fail.
        if context.board.has_messages() {
            return;
        }
        for edge in &self.edges {
            edge.join().settle();
        }
    }
}
