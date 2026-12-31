//! One turn of a workflow, from the check of the input to the saved answer.

use std::panic::AssertUnwindSafe;
use std::sync::Arc;

use agent_framework_core::StopToken;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_foundry_hosting::{
    HostedWorkflowRun, WorkflowEvents, WorkflowTurn, log_failure,
};
use agent_framework_hosting::{Outlet, TurnGuard, Work};
use agent_framework_workflows::WorkflowEvent;
use futures_util::FutureExt as _;
use serde_json::Value;

use super::Host;
use super::frame::frame;
use super::held::Frames;
use super::snapshot::{pack, unpack};
use crate::failure::Failure;
use crate::request::{InvocationRequest, asker};

/// What a turn gives to its reader. The end is always the last item.
pub(super) enum Item {
    Frame(Value),
    End(Result<(), Failure>),
}

/// A turn that did not start yet.
pub(super) struct Turn {
    pub(super) host: Arc<Host>,
    pub(super) request: Arc<InvocationRequest>,
    pub(super) run: HostedWorkflowRun,
    pub(super) input: WorkflowTurn,
    /// Nobody else can use the session meanwhile.
    pub(super) guard: TurnGuard,
}

impl Turn {
    /// Starts the turn in a task of its own. When the reader leaves, the run stops in order and its end is still saved.
    pub(super) fn start(self) -> Work<Item> {
        let stop = StopToken::new();
        Work::start(stop.clone(), move |out| self.work(stop, out))
    }

    async fn work(self, stop: StopToken, out: Outlet<Item>) {
        let open = self.host.common.open.start();
        let running = Running {
            host: &self.host,
            request: &self.request,
            stop: &stop,
            out: &out,
        };
        let end = running.turn(self.run, self.input).await;
        // The state is saved, so the caller can send its answers as soon as it reads the questions.
        drop(self.guard);
        drop(open);
        let end = match end {
            Ok(held) => {
                for frame in held {
                    out.send(Item::Frame(frame)).await;
                }
                Ok(())
            }
            Err(failure) => Err(failure),
        };
        out.send(Item::End(end)).await;
    }
}

/// A turn whose state is saved.
enum Ended {
    /// The frames that had to wait for the end.
    All(Vec<Value>),
    /// The server ends, and the caller did not read all frames.
    Missing,
}

struct Running<'a> {
    host: &'a Host,
    request: &'a InvocationRequest,
    stop: &'a StopToken,
    out: &'a Outlet<Item>,
}

impl Running<'_> {
    /// Gives the frames that had to wait for the end.
    async fn turn(
        &self,
        mut run: HostedWorkflowRun,
        input: WorkflowTurn,
    ) -> Result<Vec<Value>, Failure> {
        if run.has_finished_answer() {
            return unpack(run.snapshot());
        }
        run.check_turn(input).await.map_err(|error| {
            // The input or an agent of the workflow does not fit this host.
            Failure::of_workflow_refusal(&error).unwrap_or_else(|| {
                let what = "The workflow turn could not be prepared";
                log_failure(&self.host.common.settings.telemetry, what, &error);
                Failure::preparation()
            })
        })?;
        if self.is_over() {
            // Nothing is taken, so the caller can send the same request again.
            return Err(Failure::workflow());
        }
        let end = match run.claim().await {
            Ok(()) => {
                let steps = AssertUnwindSafe(self.steps(&mut run)).catch_unwind();
                steps.await.unwrap_or_else(|_| {
                    let text = "The workflow stopped in the middle of its work.";
                    Err(self.failed(&Error::new(ErrorKind::Workflow, text)))
                })
            }
            Err(error) => Err(self.failed(&error)),
        };
        if end.is_err()
            && let Err(error) = run.abort().await
        {
            let what = "Failed to persist interrupted Invocations workflow state";
            log_failure(&self.host.common.settings.telemetry, what, &error);
            return Err(Failure::of_workflow(&error));
        }
        match end? {
            Ended::All(held) => Ok(held),
            // The answer is saved. The same request gives it again.
            Ended::Missing => Err(Failure::workflow()),
        }
    }

    async fn steps(&self, run: &mut HostedWorkflowRun) -> Result<Ended, Failure> {
        let context = &self.request.context;
        let events = run.start(|run| {
            let run = run.value(context.clone()).value(asker(context));
            run.stop(self.stop)
        });
        let mut events = events.await.map_err(|error| self.failed(&error))?;
        let mut stored = Frames::new(self.host.stored_output);
        let mut held = Frames::new(self.host.stored_output);
        let (mut waits, mut has_all) = (false, true);
        while let Some(event) = self.next(&mut events).await {
            let event = event.map_err(|error| self.failed(&error))?;
            let next = frame(&event, &self.host.common.settings.consents);
            let Some(frame) = next.inspect_err(Failure::log)? else {
                continue;
            };
            stored.add(&frame);
            // An answer must find its question in the saved state, so the question goes out after the save.
            waits = waits || matches!(event, WorkflowEvent::Request(_));
            if !waits {
                has_all &= self.host.common.send(self.out, Item::Frame(frame)).await;
            } else if !held.add(&frame) {
                let failure = Failure::workflow_output(
                    "Workflow output after a pending request exceeds max_stored_output_bytes; the host must hold it until the turn is \
                     committed.",
                );
                failure.log();
                return Err(failure);
            }
        }
        let held = held.finish().unwrap_or_default();
        let saved = run.commit(Some(pack(stored, &held))).await;
        saved.map_err(|error| self.failed(&error))?;
        Ok(if has_all {
            Ended::All(held)
        } else {
            Ended::Missing
        })
    }

    /// The next event. At the end of the server the run stops in order.
    async fn next(&self, events: &mut WorkflowEvents) -> Option<Result<WorkflowEvent>> {
        if !self.stop.is_stopped() {
            tokio::select! {
                event = events.next() => return event,
                _ = self.host.common.open.closing().stopped() => self.stop.stop("the server ends"),
            }
        }
        events.next().await
    }

    fn is_over(&self) -> bool {
        self.stop.is_stopped() || self.host.common.open.closing().is_stopped()
    }

    /// A caller that leaves is no failure.
    fn failed(&self, error: &Error) -> Failure {
        if self.is_over() && error.kind() == ErrorKind::Cancelled {
            return Failure::workflow();
        }
        self.host.failed("Invocations workflow failed", error)
    }
}
