//! One run of a workflow for one task.

use std::panic::AssertUnwindSafe;
use std::sync::Arc;

use agent_framework_a2a::protocol::{A2AError, Part, TaskState};
use agent_framework_a2a::{ValueKind, a2a_to_workflow};
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_foundry_hosting::{InvalidHostedRequest, WorkflowSource};
use agent_framework_workflows::{DataValue, Workflow, WorkflowResult};
use futures_util::FutureExt as _;

use super::output::parts;
use crate::FAILED;
use crate::emit::Events;
use crate::request::{HostedA2ARequest, asker};
use crate::shared::Shared;
use crate::snapshots::Snapshot;

const NO_ANSWERS: &str =
    "The workflow requested external input, which A2A workflow hosting does not support.";
const RUN_FAILED: &str = "A2A workflow run failed";

/// Why a run did not come to its normal end.
enum Stop {
    /// There is no task yet, and there will be none.
    Refused(A2AError),
    /// The task fails. The caller reads the text.
    Failed(&'static str),
}

/// Does the work from the first event to the last.
pub(crate) async fn work(
    shared: &Shared,
    source: &WorkflowSource<HostedA2ARequest>,
    request: HostedA2ARequest,
    events: &Events,
) {
    let turn = Turn {
        shared,
        request: Arc::new(request),
        events,
    };
    let end = turn.run(source).await;
    if events.run.is_canceled() {
        return events.status(TaskState::Canceled, Vec::new()).await;
    }
    match end {
        Ok(parts) => {
            if !parts.is_empty() {
                events.artifact(Some(Snapshot::whole(parts))).await;
            }
            events.status(TaskState::Completed, Vec::new()).await;
        }
        Err(Stop::Refused(error)) => events.send(Err(error)).await,
        Err(Stop::Failed(text)) => {
            events
                .status(TaskState::Failed, vec![Part::text(text)])
                .await;
        }
    }
}

/// Whether a part can be the input at all. If not, only the program can change it.
fn takes_parts(workflow: &Workflow) -> bool {
    match workflow.input_types().as_slice() {
        [kind] => !ValueKind::of_data_type(kind).is_empty(),
        _ => false,
    }
}

struct Turn<'a> {
    shared: &'a Shared,
    request: Arc<HostedA2ARequest>,
    events: &'a Events,
}

impl Turn<'_> {
    async fn run(&self, source: &WorkflowSource<HostedA2ARequest>) -> Result<Vec<Part>, Stop> {
        let run = &self.events.run;
        let workflow = source.resolve(&self.request);
        let workflow = self.shared.or_stopped(run, workflow).await;
        let workflow = workflow.map_err(|error| match InvalidHostedRequest::find(&error) {
            // The function of the program wrote this text for the caller.
            Some(refusal) => Stop::Refused(A2AError::invalid_request(refusal.message())),
            None => self.refused("The A2A workflow factory failed", &error),
        })?;
        let modes = &self.shared.input_modes;
        let input = a2a_to_workflow(&self.request.message, &workflow, Some(modes));
        let input = input.map_err(|error| {
            if takes_parts(&workflow) {
                Stop::Refused(A2AError::invalid_params(error.message()))
            } else {
                self.refused("The A2A workflow has no usable input", &error)
            }
        })?;
        self.events.status(TaskState::Working, Vec::new()).await;
        // Nothing runs for a task that is not in the store.
        self.events.saved().await;
        if run.stop.is_stopped() {
            return Err(Stop::Failed(FAILED));
        }
        let work = AssertUnwindSafe(self.result(&workflow, input)).catch_unwind();
        let result = work.await.unwrap_or_else(|_| {
            let text = "The workflow stopped in the middle of its work.";
            Err(Error::new(ErrorKind::Workflow, text))
        });
        let result = result.map_err(|error| self.failed(&error))?;
        if !result.requests().is_empty() {
            return Err(Stop::Failed(NO_ANSWERS));
        }
        parts(&result, &self.shared.output_modes).map_err(|error| self.failed(&error))
    }

    /// At the end of the server the workflow stops in order.
    async fn result(&self, workflow: &Workflow, input: DataValue) -> Result<WorkflowResult> {
        let (stop, context) = (&self.events.run.stop, &self.request.context);
        let run = workflow.run(input).stop(stop);
        let run = run.value(context.clone()).value(asker(context));
        let mut run = run.into_future();
        tokio::select! {
            result = &mut run => return result,
            _ = self.shared.open.closing().stopped() => stop.stop("the server ends"),
        }
        run.await
    }

    fn refused(&self, what: &str, error: &Error) -> Stop {
        self.shared.log(&self.events.run, what, error);
        Stop::Refused(A2AError::internal(FAILED))
    }

    fn failed(&self, error: &Error) -> Stop {
        self.shared.log(&self.events.run, RUN_FAILED, error);
        Stop::Failed(FAILED)
    }
}
