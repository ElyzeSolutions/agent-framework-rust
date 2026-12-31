//! The events of a turn while it runs.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_framework_core::types::Result;
use agent_framework_workflows::{RunState, Workflow, WorkflowEvent, WorkflowStream};
use futures_util::StreamExt as _;

use super::unfinished::{Unfinished, is_empty_end};
use super::writes::{Writes, check_live_sessions, misuse};
use crate::InvalidHostedRequest;

/// The events of a workflow, see [`HostedWorkflowRun::start`](super::HostedWorkflowRun::start).
///
/// The workflow goes on only while somebody reads the events. A dropped value stops the work and saves nothing.
#[must_use = "the workflow does nothing before you read its events"]
pub struct WorkflowEvents {
    stream: Option<WorkflowStream>,
    workflow: Workflow,
    writes: Option<Arc<Writes>>,
    unfinished: Unfinished,
    is_finished: Arc<AtomicBool>,
}

impl std::fmt::Debug for WorkflowEvents {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WorkflowEvents")
    }
}

impl WorkflowEvents {
    pub(super) fn new(
        stream: Option<WorkflowStream>,
        workflow: Workflow,
        writes: Option<Arc<Writes>>,
        is_finished: Arc<AtomicBool>,
    ) -> Self {
        let unfinished = Unfinished::new(&workflow);
        Self {
            stream,
            workflow,
            writes,
            unfinished,
            is_finished,
        }
    }

    /// The next event, or nothing after a good end. An error ends the turn: then call
    /// [`abort`](super::HostedWorkflowRun::abort).
    pub async fn next(&mut self) -> Option<Result<WorkflowEvent>> {
        let step = self.step().await.transpose()?;
        if step.is_err() {
            self.stream = None;
        }
        Some(step)
    }

    async fn step(&mut self) -> Result<Option<WorkflowEvent>> {
        while let Some(stream) = &mut self.stream {
            let Some(event) = stream.next().await else {
                return self.finish().await.map(|()| None);
            };
            let event = event?;
            self.unfinished.see(&event)?;
            match &event {
                WorkflowEvent::SuperstepCompleted { .. } => self.check_state().await?,
                WorkflowEvent::Request(_) if self.writes.is_none() => {
                    let text = "Approval and user-input continuation requires store=true.";
                    return Err(InvalidHostedRequest::turn(text).into());
                }
                _ => {}
            }
            if !is_empty_end(&event) {
                return Ok(Some(event));
            }
        }
        Ok(None)
    }

    /// It takes `&mut`, because the stream cannot be shared between threads, and a host reads the events in a task.
    async fn check_state(&mut self) -> Result<()> {
        match &self.writes {
            Some(writes) => writes.failure(),
            None => check_live_sessions(&self.workflow).await,
        }
    }

    async fn finish(&mut self) -> Result<()> {
        self.unfinished.check()?;
        self.check_state().await?;
        let Some(stream) = self.stream.take() else {
            return Ok(());
        };
        let state = stream.finish().await?.final_state();
        if !matches!(
            state,
            Some(RunState::Idle | RunState::IdleWithPendingRequests)
        ) {
            return Err(misuse("The workflow did not finalize successfully."));
        }
        self.is_finished.store(true, Ordering::Release);
        Ok(())
    }
}
