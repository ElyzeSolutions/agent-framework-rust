//! What a workflow keeps between its runs, and how it becomes a checkpoint and comes back.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, MutexGuard, PoisonError};

use agent_framework_core::telemetry::log_text;
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use serde_json::Value;
use tracing::{info, warn};

use super::{EdgeRunner, RunnerContext};
use crate::checkpoint::checkpoint_error;
use crate::run::SESSION;
use crate::{
    CheckpointStorage, Executor, RunState, Workflow, WorkflowCheckpoint, WorkflowGraph,
    WorkflowMessage,
};

const EXECUTOR_STATE: &str = "_executor_state";
const EDGE_STATE: &str = "_edge_state";
const GRAPH_CHANGED: &str = "Workflow graph has changed since the checkpoint was created. Please rebuild the original \
                             workflow before resuming.";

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
        let mut edges = JsonMap::new();
        for edge in &self.edges {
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
        for message in context.board.messages() {
            let messages = checkpoint.messages.entry(message.source_id.clone());
            messages.or_default().push(message);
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
    pub(crate) fn empty_edges(&self) -> Result<()> {
        self.edges.iter().try_for_each(|edge| edge.restore(None))
    }

    /// Replaces everything that the workflow holds with a checkpoint.
    pub(crate) async fn restore(
        &self,
        checkpoint: WorkflowCheckpoint,
        graph: &WorkflowGraph,
        signature: &str,
        context: &RunnerContext,
    ) -> Result<()> {
        if checkpoint.graph_signature_hash != signature {
            return Err(checkpoint_error(GRAPH_CHANGED));
        }
        let id = checkpoint.checkpoint_id.clone();
        let restored = self.restore_parts(checkpoint, graph, context).await;
        restored.map_err(|error| restore_error(&id, error))?;
        info!("Successfully restored workflow from checkpoint: {id}");
        Ok(())
    }

    async fn restore_parts(
        &self,
        checkpoint: WorkflowCheckpoint,
        graph: &WorkflowGraph,
        context: &RunnerContext,
    ) -> Result<()> {
        let mut state = checkpoint.state;
        let executors = state.remove(EXECUTOR_STATE);
        let mut edges = match state.remove(EDGE_STATE) {
            None => JsonMap::new(),
            Some(Value::Object(edges)) => edges,
            Some(_) => {
                let text = "Edge states in shared state is not a dictionary. Unable to restore.";
                return Err(checkpoint_error(text));
            }
        };
        context.board.reset();
        context.state().clear();
        context.state().import(state);
        restore_executors(executors, graph).await?;
        for edge in &self.edges {
            edge.restore(edges.remove(&edge.key()))?;
        }
        for message in in_order(checkpoint.messages) {
            context.send(message);
        }
        for request in checkpoint.pending_request_info_events.into_values() {
            if !context.board.ask(request) {
                return Err(checkpoint_error("Two open requests have the same ID."));
            }
        }
        let mut progress = self.progress();
        progress.iteration = checkpoint.iteration_count;
        progress.last_checkpoint = Some(checkpoint.checkpoint_id);
        Ok(())
    }
}

/// Every failure of a restore is an error of the kind `WorkflowCheckpoint`.
pub(crate) fn restore_error(id: &str, error: Error) -> Error {
    if error.kind() == ErrorKind::WorkflowCheckpoint {
        return error;
    }
    checkpoint_error(format!("Failed to restore from checkpoint {id}")).with_source(error)
}

async fn restore_executors(saved: Option<Value>, graph: &WorkflowGraph) -> Result<()> {
    let saved = match saved {
        None => return Ok(()),
        Some(Value::Object(saved)) => saved,
        Some(_) => {
            let text = "Executor states in shared state is not a dictionary. Unable to restore.";
            return Err(checkpoint_error(text));
        }
    };
    for (id, values) in saved {
        let Value::Object(values) = values else {
            let text = format!("Executor state for {id} is not a dictionary. Unable to restore.");
            return Err(checkpoint_error(text));
        };
        let executor = graph.executor(&id).ok_or_else(|| {
            checkpoint_error(format!("Executor {id} not found during state restoration."))
        })?;
        executor.restore_state(values).await.map_err(|error| {
            let text = format!("Executor {id} failed to restore its state");
            checkpoint_error(text).with_source(error)
        })?;
    }
    Ok(())
}

fn in_order(messages: BTreeMap<String, Vec<WorkflowMessage>>) -> Vec<WorkflowMessage> {
    messages.into_values().flatten().collect()
}
