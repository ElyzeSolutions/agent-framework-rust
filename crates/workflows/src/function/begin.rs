//! What a run of a function workflow starts with, and which answers count.

use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, Result};
use serde_json::Value;
use tracing::warn;

use super::context::mismatch;
use super::place::Replay;
use super::workflow::FunctionWorkflow;
use crate::checkpoint::checkpoint_error;
use crate::run::fit_answer;
use crate::{CheckpointStorage, DataValue, WorkflowRun};

/// Finds what the run starts with: the new message, the last pause or a checkpoint.
pub(super) async fn begin(
    run: &WorkflowRun<FunctionWorkflow>,
    storage: Option<&Arc<dyn CheckpointStorage>>,
) -> Result<Replay> {
    let workflow = &run.workflow;
    let paused = workflow.paused();
    if let Some(paused) = paused.as_ref().filter(|_| run.answers.is_empty()) {
        let what = if run.message.is_some() {
            "a fresh message"
        } else {
            "a checkpoint restore"
        };
        // Safe in a log: `what` is a text of this function.
        warn!(
            "Workflow {} received {what} while {} request_info event(s) are still pending from an unfinished request/response cycle. \
             Deliver responses to complete the pending cycle before starting new input.",
            workflow.name(),
            paused.requests.len()
        );
    }
    let mut replay = if let Some(id) = &run.checkpoint_id {
        let storage = storage.ok_or_else(|| {
            invalid(
                "Cannot restore from checkpoint: either provide a storage for the run or build the workflow with one."
                    .to_owned(),
            )
        })?;
        load(workflow, storage, id).await?
    } else if let Some(message) = &run.message {
        Replay::new(message.clone())
    } else {
        // Without a pause nothing is open, and the check of the answers says it.
        paused.unwrap_or_else(|| Replay::new(DataValue::json(Value::Null)))
    };
    if !replay.requests.is_empty() {
        run.caller.check(replay.owner.as_deref())?;
    }
    take_answers(run, &mut replay)?;
    replay.owner = run.caller.owner(replay.owner.take());
    // The function asks again for each answer that is still missing.
    replay.requests.clear();
    Ok(replay)
}

async fn load(
    workflow: &FunctionWorkflow,
    storage: &Arc<dyn CheckpointStorage>,
    id: &str,
) -> Result<Replay> {
    let checkpoint = storage.load(id).await?;
    if checkpoint.graph_signature_hash != workflow.signature_hash() {
        return Err(checkpoint_error(format!(
            "Checkpoint '{id}' was created by a different version of workflow '{}' and is not compatible with the current version.",
            checkpoint.workflow_name
        )));
    }
    Replay::restore(checkpoint).map_err(|error| crate::runner::restore_error(id, error))
}

/// An answer counts only for a question that somebody saw, and only one time. So nobody can agree to something in advance. The same
/// answer can come again: a caller can send all answers of a conversation each time.
fn take_answers(run: &WorkflowRun<FunctionWorkflow>, replay: &mut Replay) -> Result<()> {
    let is_open = |(id, _): &(String, DataValue)| replay.requests.contains_key(id);
    if !run.answers.is_empty() && !run.answers.iter().any(is_open) {
        return Err(not_asked(run, replay));
    }
    for (id, answer) in &run.answers {
        let Some(request) = replay.requests.get(id) else {
            match replay.answers.get(id) {
                Some(earlier) if earlier == answer => continue,
                Some(_) => {
                    let text = format!("The request '{id}' already has another answer.");
                    return Err(invalid(text));
                }
                None => return Err(not_asked(run, replay)),
            }
        };
        let wanted = &request.response_type;
        if !fit_answer(answer, wanted).data_type().can_fit(wanted) {
            return Err(mismatch(id, wanted, answer));
        }
        replay.answers.insert(id.clone(), answer.clone());
    }
    Ok(())
}

/// The error for answers to questions that are not open.
fn not_asked(run: &WorkflowRun<FunctionWorkflow>, replay: &Replay) -> Error {
    let name = run.workflow.name();
    let open: Vec<&str> = replay.requests.keys().map(String::as_str).collect();
    let ids = run.answers.iter().map(|(id, _)| id.as_str());
    let ids = Value::from(ids.filter(|id| !open.contains(id)).collect::<Vec<_>>());
    if open.is_empty() {
        return invalid(format!(
            "The responses {ids} do not correspond to any pending request of workflow '{name}'. The workflow has no pending \
             request_info events."
        ));
    }
    let open = Value::from(open);
    invalid(format!(
        "The responses {ids} do not answer any of the pending requests {open} of workflow '{name}'."
    ))
}

fn invalid(message: String) -> Error {
    Error::new(ErrorKind::InvalidValue, message)
}
