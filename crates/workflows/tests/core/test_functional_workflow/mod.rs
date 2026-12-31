//! Python: `core/tests/workflow/test_functional_workflow.py`.

mod agents;
mod asking;
mod asking_in_steps;
mod basics;
mod checkpoints;
mod events;
mod identity;
mod pauses;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_core::types::ErrorKind;
use agent_framework_workflows::{
    BoxError, CheckpointStorage as _, FunctionOutput, FunctionWorkflow, FunctionWorkflowBuilder,
    InMemoryCheckpointStorage, RunContext, RunState, Step, WorkflowData, WorkflowEvent,
    WorkflowResult,
};

use crate::helpers::shared;

pub fn add_one() -> Step<i64, i64> {
    Step::new("add_one", |number, _| async move { Ok(number + 1) })
}

/// A workflow with the name `wf`.
pub fn flow<I, T, F, R>(function: F) -> FunctionWorkflowBuilder
where
    I: WorkflowData,
    T: FunctionOutput,
    F: Fn(I, RunContext) -> R + Send + Sync + 'static,
    R: Future<Output = Result<T, BoxError>> + Send + 'static,
{
    FunctionWorkflow::builder("wf", function)
}

/// A workflow that is only this step.
pub fn only_step(step: Step<i64, i64>) -> FunctionWorkflowBuilder {
    flow(move |number: i64, run| {
        let step = step.clone();
        async move { run.step(&step, number).await }
    })
}

/// A step that counts how often it runs, and then adds one.
pub fn counted(name: &str) -> (Step<i64, i64>, Arc<AtomicUsize>) {
    let count = Arc::new(AtomicUsize::new(0));
    let calls = Arc::clone(&count);
    let step = Step::new(name, move |number, _| {
        calls.fetch_add(1, Ordering::Relaxed);
        async move { Ok(number + 1) }
    });
    (step, count)
}

pub fn times(count: &AtomicUsize) -> usize {
    count.load(Ordering::Relaxed)
}

/// Asks for a number with the id `y`, as a step.
pub fn ask_step() -> Step<(), i64> {
    Step::new("ask", |(), run: RunContext| async move {
        // The parts beside this step start first.
        tokio::task::yield_now().await;
        run.ask_with_id("y", "y?".to_owned()).await
    })
}

/// A new storage, and a workflow that uses it.
pub fn stored(
    build: FunctionWorkflowBuilder,
) -> (FunctionWorkflow, Arc<InMemoryCheckpointStorage>) {
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    (build.checkpoints(shared(&storage)).build(), storage)
}

/// The ids of the checkpoints of `wf`, the first one first.
pub async fn saved(storage: &InMemoryCheckpointStorage) -> Vec<String> {
    let all = storage.list("wf").await.unwrap();
    all.into_iter().map(|one| one.checkpoint_id).collect()
}

pub fn is_paused(result: &WorkflowResult) {
    let state = Some(RunState::IdleWithPendingRequests);
    assert_eq!(result.final_state(), state);
    assert_eq!(result.output_values().len(), 0);
}

pub fn names(result: &WorkflowResult) -> Vec<&str> {
    result.events().iter().map(WorkflowEvent::name).collect()
}

pub fn count(result: &WorkflowResult, name: &str) -> usize {
    names(result).iter().filter(|one| **one == name).count()
}

/// The run fails with an error of this kind and this text.
pub fn fails(
    result: Result<WorkflowResult, agent_framework_core::types::Error>,
    kind: ErrorKind,
    text: &str,
) {
    let error = result.unwrap_err();
    assert_eq!(error.kind(), kind, "{error}");
    assert!(error.to_string().contains(text), "{error}");
}
