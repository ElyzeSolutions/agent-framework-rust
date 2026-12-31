//! Runs one executor of a workflow as a step of the scheduler.

use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_workflows::{
    Executor, MessageKind, RunnerContext, Workflow, WorkflowEvent, WorkflowMessage,
};
use serde_json::Value;

use super::wire::{StepInput, StepOutput, fits};
use crate::invalid;
use crate::worker::{ActivityCall, ActivityHandler, Fault};

/// Makes the workflow new.
pub(super) type Make = Arc<dyn Fn() -> Result<Workflow> + Send + Sync>;

/// One executor as a step.
pub(super) struct ExecutorStep {
    pub(super) make: Make,
    /// The name of the workflow that has the executor. It can be inside of the one that `make` gives.
    pub(super) workflow: String,
    pub(super) executor: String,
}

impl ActivityHandler for ExecutorStep {
    fn call(&self, call: ActivityCall) -> BoxFuture<'_, Result<Value, Fault>> {
        Box::pin(async move {
            let work = self.work(call.input);
            tokio::select! {
                biased;
                result = work => Ok(result?),
                // The step is not done, so another worker does it again.
                _ = call.ending.stopped() => Err(Fault::Redeliver),
            }
        })
    }
}

impl ExecutorStep {
    async fn work(&self, input: Value) -> Result<Value> {
        // The error of the reader can have a part of the input.
        let input: StepInput = serde_json::from_value(input)
            .map_err(|_| invalid("The input of a workflow step has a wrong form."))?;
        // A new workflow for each step: nothing of the run of one person stays for the next one.
        let workflow = find(fresh(&self.make)?, &self.workflow);
        let gone = || {
            let text = format!("The workflow has no executor '{}' any more.", self.executor);
            Error::new(ErrorKind::Workflow, text)
        };
        let workflow = workflow.ok_or_else(gone)?;
        let executor = workflow.graph().executor(&self.executor);
        let output = run(&workflow, executor.ok_or_else(gone)?, input).await?;
        Ok(serde_json::to_value(output)?)
    }
}

/// Makes the workflow, and refuses one that another step had. Its executors can keep values of another person.
fn fresh(make: &Make) -> Result<Workflow> {
    let workflow = make()?;
    workflow.reserve().map_err(|error| {
        let text = "A durable workflow must be new each time, with new executors and without a storage of its own.";
        invalid(text).with_source(error)
    })?;
    Ok(workflow)
}

/// The workflow with this name: this one, or one inside of it.
pub(super) fn find(workflow: Workflow, name: &str) -> Option<Workflow> {
    if workflow.name() == name {
        return Some(workflow);
    }
    let executors = workflow.graph().executors().iter();
    let mut inner = executors.filter_map(Executor::workflow);
    inner.find_map(|inner| find(inner.clone(), name))
}

async fn run(workflow: &Workflow, executor: &Executor, input: StepInput) -> Result<StepOutput> {
    let StepInput {
        delivery,
        state: before,
        memory,
        place,
    } = input;
    let context = RunnerContext::new();
    let context = context.designation(workflow.designation().clone());
    let context = context.value(place);
    context.state().import(before.clone());
    if let Some(memory) = memory {
        executor.restore_state(memory).await?;
    }
    if delivery.message.kind == MessageKind::Response && !is_admitted(executor, &delivery.message)?
    {
        return Ok(StepOutput::default());
    }
    executor.run(delivery, &context).await?;
    let (changed, deleted) = changes(&before, &context);
    let mut events = context.take_events();
    // The scheduler has the message already, and the other two have nothing new.
    events.retain(|event| {
        !matches!(
            event,
            WorkflowEvent::ExecutorInvoked { .. } | WorkflowEvent::ExecutorCompleted { .. }
        )
    });
    Ok(StepOutput {
        is_admitted: true,
        messages: context.take_messages(),
        events,
        changed,
        deleted,
        memory: executor.save_state().await?,
    })
}

/// Checks the answer of the outside against the question.
///
/// An error is a mistake in the workflow. An answer that does not fit is no error: the question stays open.
fn is_admitted(executor: &Executor, message: &WorkflowMessage) -> Result<bool> {
    let request = message.request.as_ref();
    let request = request.ok_or_else(|| invalid("The answer has no question."))?;
    let (question, answer) = (request.data.data_type(), &request.response_type);
    if !executor.can_answer(question, answer) {
        let text = format!(
            "No response handler found for HITL response in executor '{}'. Request type: {question}, Response type: {answer}",
            executor.id()
        );
        return Err(Error::new(ErrorKind::Workflow, text));
    }
    // The question says the type, also when the handler takes more.
    Ok(fits(&message.data.to_json()?, answer)
        && executor.can_handle(message)
        && executor.check_answer(request, &message.data).is_ok())
}

/// What the executor changed in the shared state. A value that it set again counts as a change, because another executor of the same
/// round can have changed it, too.
fn changes(before: &JsonMap, context: &RunnerContext) -> (JsonMap, Vec<String>) {
    let state = context.state();
    let pending = state.changes();
    let mut after = state.export();
    // The executor can also commit or clear the state itself.
    let mut deleted: Vec<String> = before
        .keys()
        .filter(|key| !after.contains_key(*key))
        .cloned()
        .collect();
    after.retain(|key, value| before.get(key) != Some(value));
    for (key, value) in pending {
        deleted.retain(|gone| *gone != key);
        if let Some(value) = value {
            after.insert(key, value);
        } else {
            after.remove(&key);
            deleted.push(key);
        }
    }
    (after, deleted)
}
