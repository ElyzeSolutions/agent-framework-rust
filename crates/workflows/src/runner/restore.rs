//! How a workflow takes back a checkpoint: first all that can fail, then all that changes the workflow.

use std::collections::HashSet;

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use serde_json::Value;
use tracing::info;

use super::join::{Waiting, first_part};
use super::{Engine, RunnerContext};
use crate::checkpoint::checkpoint_error;
use crate::{Executor, RequestInfo, WorkflowCheckpoint, WorkflowGraph};

pub(super) const EXECUTOR_STATE: &str = "_executor_state";
pub(super) const EDGE_STATE: &str = "_edge_state";
/// In the facts of a checkpoint: how many of the messages at each join belong to runs that ended well.
pub(super) const SETTLED: &str = "_settled_messages";
const GRAPH_CHANGED: &str = "Workflow graph has changed since the checkpoint was created. Please rebuild the original \
                             workflow before resuming.";

/// The parts of a checkpoint, read and checked.
struct Parts<'a> {
    executors: Vec<(&'a Executor, JsonMap)>,
    /// What waits at each group of edges, and the part of it that a failure brings back.
    joins: Vec<(Waiting, Waiting)>,
    state: JsonMap,
    requests: Vec<RequestInfo>,
}

impl Engine {
    /// Replaces everything that the workflow holds with a checkpoint. A failure changes nothing, see [`restore_executors`] for the one
    /// exception.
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
        mut checkpoint: WorkflowCheckpoint,
        graph: &WorkflowGraph,
        context: &RunnerContext,
    ) -> Result<()> {
        let messages = checkpoint.take_messages();
        let id = checkpoint.checkpoint_id.clone();
        let iteration = checkpoint.iteration_count;
        let parts = self.read(checkpoint, graph)?;
        let worked = self.progress().worked;
        restore_executors(parts.executors, worked).await?;
        // From here on nothing fails and nothing waits, so nobody sees a half of it.
        context.board.reset();
        context.state().clear();
        context.state().import(parts.state);
        for (edge, (waiting, rest)) in self.edges.iter().zip(parts.joins) {
            edge.join().replace(waiting, rest);
        }
        for message in messages {
            context.send(message);
        }
        for request in parts.requests {
            // No other request has this id: `read` looked.
            let _is_new = context.board.ask(request);
        }
        let mut progress = self.progress();
        progress.worked = true;
        progress.iteration = iteration;
        progress.last_checkpoint = Some(id);
        Ok(())
    }

    fn read<'a>(
        &self,
        checkpoint: WorkflowCheckpoint,
        graph: &'a WorkflowGraph,
    ) -> Result<Parts<'a>> {
        let mut state = checkpoint.state;
        let executors = read_executors(state.remove(EXECUTOR_STATE), graph)?;
        let mut saved = match state.remove(EDGE_STATE) {
            None => JsonMap::new(),
            Some(Value::Object(saved)) => saved,
            Some(_) => {
                let text = "Edge states in shared state is not a dictionary. Unable to restore.";
                return Err(checkpoint_error(text));
            }
        };
        let settled = checkpoint.metadata.get(SETTLED);
        let edges = self.edges.iter();
        let joins = edges
            .map(|edge| {
                let key = edge.key();
                let waiting = edge.read(saved.remove(&key))?;
                let rest = first_part(&waiting, settled.and_then(|all| all.get(&key)));
                Ok((waiting, rest))
            })
            .collect::<Result<_>>()?;
        let requests: Vec<RequestInfo> = checkpoint
            .pending_request_info_events
            .into_values()
            .collect();
        let mut ids = HashSet::new();
        if !requests.iter().all(|one| ids.insert(&one.request_id)) {
            return Err(checkpoint_error("Two open requests have the same ID."));
        }
        Ok(Parts {
            executors,
            joins,
            state,
            requests,
        })
    }
}

/// Every failure of a restore is an error of the kind `WorkflowCheckpoint`.
pub(crate) fn restore_error(id: &str, error: Error) -> Error {
    if error.kind() == ErrorKind::WorkflowCheckpoint {
        return error;
    }
    checkpoint_error(format!("Failed to restore from checkpoint {id}")).with_source(error)
}

fn read_executors(
    saved: Option<Value>,
    graph: &WorkflowGraph,
) -> Result<Vec<(&Executor, JsonMap)>> {
    let saved = match saved {
        None => return Ok(Vec::new()),
        Some(Value::Object(saved)) => saved,
        Some(_) => {
            let text = "Executor states in shared state is not a dictionary. Unable to restore.";
            return Err(checkpoint_error(text));
        }
    };
    let mut executors = Vec::with_capacity(saved.len());
    for (id, values) in saved {
        let Value::Object(values) = values else {
            let text = format!("Executor state for {id} is not a dictionary. Unable to restore.");
            return Err(checkpoint_error(text));
        };
        let executor = graph.executor(&id).ok_or_else(|| {
            checkpoint_error(format!("Executor {id} not found during state restoration."))
        })?;
        // Without a place for it, the state changes nothing.
        if executor.takes_state() {
            executors.push((executor, values));
        }
    }
    Ok(executors)
}

/// Gives each executor its state. When one fails, all get their old state back. The error names each one that cannot get it back,
/// because nothing saved it.
///
/// A workflow that never worked holds nothing of a person, so the functions of its authors are not asked to save: as in .NET, a restore
/// there calls none of them.
async fn restore_executors(saved: Vec<(&Executor, JsonMap)>, worked: bool) -> Result<()> {
    let mut old = Vec::with_capacity(saved.len());
    for (executor, values) in saved {
        let before = if worked || !executor.saves_by_function() {
            executor.save_state().await
        } else {
            Ok(None)
        };
        old.push((executor, before));
        let Err(error) = executor.restore_state(values).await else {
            continue;
        };
        let changed = put_back(old).await;
        let mut text = format!("Executor {} failed to restore its state.", executor.id());
        if changed.is_empty() {
            text.push_str(" The workflow is as it was before.");
        } else {
            text.push_str(" These executors can have a part of the new state, everything else is as it was before: ");
            text.push_str(&changed.join(", "));
        }
        return Err(checkpoint_error(text).with_source(error));
    }
    Ok(())
}

/// Gives the executors their old state, and returns the ids of those that cannot take it.
async fn put_back(old: Vec<(&Executor, Result<Option<JsonMap>>)>) -> Vec<&str> {
    let mut changed = Vec::new();
    // Two executors can share a memory. The first one saved it before anybody changed it, so it comes last.
    for (executor, old) in old.into_iter().rev() {
        let is_back = match old {
            Ok(Some(old)) => executor.restore_state(old).await.is_ok(),
            Ok(None) | Err(_) => false,
        };
        if !is_back {
            changed.push(executor.id());
        }
    }
    changed
}
