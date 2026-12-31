//! The run of the workflow for one request, and its end.

use std::collections::BTreeSet;
use std::sync::Arc;

use agent_framework_core::telemetry::log_text;
use agent_framework_core::types::{ErrorKind, JsonMap, Message, Result};
use agent_framework_core::{Emitter, StopToken, Values};
use agent_framework_workflows::{
    CheckpointStorage, DataValue, RequestInfo, RunValues, Workflow, WorkflowEvent, WorkflowRun,
};
use futures_util::StreamExt;

use super::WorkflowWriter;
use super::owned::OwnedCheckpoints;
use super::served::{Thread, Turn};
use crate::protocol::{Event, EventKind};
use crate::resume::ResumeProblem;
use crate::snapshots::{SnapshotBuilder, ThreadSession, run_started};

/// The name under which the tools of the agents find the values of the client.
const FORWARDED: &str = "forwarded_props";

/// The parts of a request that write.
pub(super) struct Work {
    pub(super) out: Emitter<Event>,
    pub(super) writer: WorkflowWriter,
    pub(super) thread: Thread,
    pub(super) run_id: String,
    pub(super) snapshots: ThreadSession,
    /// Makes the snapshot out of the events. There is none without a store.
    pub(super) builder: Option<SnapshotBuilder>,
    /// The last event. It goes out when the workflow is free again, so the next request of the client never finds it busy.
    pub(super) end: Option<Event>,
}

/// What the workflow does for the request.
pub(super) struct Task {
    pub(super) turn: Turn,
    pub(super) storage: Option<Arc<OwnedCheckpoints>>,
    pub(super) checkpoint_id: Option<String>,
    pub(super) messages: Vec<Message>,
    /// Is the last message of the client a new one of the person?
    pub(super) is_new_message: bool,
    pub(super) answers: Vec<(String, DataValue)>,
    pub(super) cancelled: BTreeSet<String>,
    /// The last run was cut, and maybe nobody saw its questions.
    pub(super) asks_again: bool,
    pub(super) forwarded_props: Option<JsonMap>,
    pub(super) values: Values,
    pub(super) stop: StopToken,
}

impl Work {
    pub(super) async fn send_all(&self, events: impl IntoIterator<Item = Event>) {
        for event in events {
            self.out.send(event).await;
        }
    }

    pub(super) async fn refuse(&self, problem: ResumeProblem) {
        let error = EventKind::RunError {
            message: problem.message,
            code: Some(problem.code.to_owned()),
        };
        let start = run_started(&self.run_id, &self.thread.id);
        self.send_all([start, error.into()]).await;
    }

    /// Sends the events, and keeps the last one of the run back.
    async fn show(&mut self, events: Vec<Event>) {
        for event in events {
            if let Some(builder) = &mut self.builder {
                builder.observe(&event);
            }
            if event.is_run_end() {
                self.end = Some(event);
            } else {
                self.out.send(event).await;
            }
        }
    }
}

pub(super) async fn run(mut work: Work, task: Task) -> Result<()> {
    let closed: BTreeSet<String> = {
        let answered = task.answers.iter().map(|(id, _)| id.clone());
        answered.chain(task.cancelled.iter().cloned()).collect()
    };
    let workflow = task.turn.workflow().clone();
    task.turn.begin(&work.thread);
    let pause = if task.asks_again {
        let open = workflow.open_requests();
        for request in open {
            let events = work.writer.write(&WorkflowEvent::Request(request));
            work.show(events).await;
        }
        workflow.last_checkpoint_id()
    } else {
        work_on(&mut work, &task).await?;
        pause_id(&workflow, task.storage.as_deref()).await
    };
    let open = workflow.open_requests();
    let events = work.writer.finish(&open, pause.as_deref());
    work.show(events).await;

    let has_failed = work.writer.has_failed();
    if has_failed {
        // The questions are gone from the workflow, so the screen must not show them again.
        let is_open = |id: &String| open.iter().any(|request| request.request_id == *id);
        let gone: BTreeSet<String> = closed.into_iter().filter(|id| !is_open(id)).collect();
        if !gone.is_empty() {
            work.snapshots.clear_interrupts(Some(&gone)).await;
        }
    } else if let Some(mut builder) = work.builder.take() {
        work.snapshots.save(builder.build()).await;
    }
    task.turn.finish(has_failed);
    let end = work.end.take();
    work.send_all(end).await;
    Ok(())
}

/// Closed questions and answers first, then a new message.
async fn work_on(work: &mut Work, task: &Task) -> Result<()> {
    let workflow = task.turn.workflow();
    let is_message = if task.cancelled.is_empty() {
        let goes_on = !task.answers.is_empty() || task.checkpoint_id.is_some();
        if goes_on {
            follow(work, task, answer(task), false).await?;
        }
        !goes_on && !task.messages.is_empty()
    } else {
        // Nobody waits for an answer after a cancel alone, so the screen gets no progress of it.
        let is_quiet = task.answers.is_empty();
        follow(work, task, answer(task), is_quiet).await?;
        is_quiet && task.is_new_message && workflow.open_requests().is_empty()
    };
    if is_message && !work.writer.has_failed() {
        let messages = DataValue::new(task.messages.clone());
        follow(work, task, workflow.run(messages), false).await?;
    }
    Ok(())
}

/// The run that goes on from a checkpoint or from the open questions.
fn answer(task: &Task) -> WorkflowRun {
    let mut run = task.turn.workflow().resume();
    if let Some(id) = &task.checkpoint_id {
        run = run.checkpoint(id.as_str());
    }
    if !task.cancelled.is_empty() {
        run = run.cancel(task.cancelled.iter().cloned());
    }
    for (id, answer) in &task.answers {
        run = run.answer(id.as_str(), answer.clone());
    }
    run
}

/// Runs the workflow and shows its events. An error of the workflow is an event. Only a stop is an error here.
async fn follow(work: &mut Work, task: &Task, run: WorkflowRun, is_quiet: bool) -> Result<()> {
    let mut run = run.typed_values(task.values.clone()).stop(&task.stop);
    if let Some(storage) = &task.storage {
        run = run.storage(Arc::<OwnedCheckpoints>::clone(storage) as Arc<dyn CheckpointStorage>);
    }
    if let Some(props) = &task.forwarded_props {
        run = run.values(RunValues::new().with(FORWARDED, props.clone()));
    }
    let mut events = run.stream();
    while let Some(event) = events.next().await {
        match event {
            Ok(event) => {
                if let WorkflowEvent::Request(request) = &event {
                    task.turn.give(&request.request_id, &work.thread);
                }
                if !(is_quiet && is_progress(&event)) {
                    let events = work.writer.write(&event);
                    work.show(events).await;
                }
            }
            Err(error) if error.kind() == ErrorKind::Cancelled => return Err(error),
            Err(error) => {
                if !work.writer.has_failed() {
                    tracing::error!(error = %log_text(&error), "Workflow AG-UI stream failed");
                }
                let events = work.writer.fail(&format!("{:?}", error.kind()));
                work.show(events).await;
            }
        }
    }
    Ok(())
}

const fn is_progress(event: &WorkflowEvent) -> bool {
    matches!(
        event,
        WorkflowEvent::Started
            | WorkflowEvent::Status { .. }
            | WorkflowEvent::SuperstepStarted { .. }
            | WorkflowEvent::SuperstepCompleted { .. }
            | WorkflowEvent::ExecutorInvoked { .. }
            | WorkflowEvent::ExecutorCompleted { .. }
            | WorkflowEvent::ExecutorBypassed { .. }
    )
}

/// The checkpoint of this pause. A client goes on from it, so it must have all open questions. An older one, or one that nobody can
/// read, is worse than none.
async fn pause_id(workflow: &Workflow, storage: Option<&OwnedCheckpoints>) -> Option<String> {
    let open = workflow.open_requests();
    if open.is_empty() {
        return None;
    }
    let id = workflow.new_checkpoint_id()?;
    let checkpoint = storage?.find(&id).await.ok()??;
    let known = &checkpoint.pending_request_info_events;
    let is_known = |request: &RequestInfo| known.contains_key(&request.request_id);
    open.iter().all(is_known).then_some(id)
}
