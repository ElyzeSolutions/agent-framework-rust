//! The events of a workflow, in rounds. The caller gets the items of a round only after the state of this round is saved.

use std::collections::{BTreeMap, BTreeSet};

use agent_framework_core::StopToken;
use agent_framework_core::types::Result as Outcome;
use agent_framework_foundry_hosting::{HostedWorkflowRun, WorkflowEvents, log_failure};
use agent_framework_workflows::{RequestInfo, WorkflowEvent};

use super::Host;
use super::project::{Projection, Step, count};
use super::snapshot;
use crate::answer::{End, Held};
use crate::failure::{Failure, Result};
use crate::output::Output;
use crate::server::{Exchange, Sink};

/// A round that ended, and its checkpoint is written.
struct Round {
    checkpoint: Option<String>,
    pending: BTreeMap<String, RequestInfo>,
    /// No work and no question is left.
    is_at_end: bool,
}

/// Which steps are the last ones of the answer.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Last {
    No,
    Yes,
    /// Only when the checkpoint has no more work.
    AtEnd,
}

/// A workflow that has claimed its conversation.
pub(super) struct Flow<'a> {
    pub(super) host: &'a Host,
    pub(super) exchange: &'a Exchange,
    pub(super) sink: &'a Sink,
    pub(super) output: &'a mut Output,
    pub(super) run: &'a mut HostedWorkflowRun,
    /// The id at the workflow for each id that the caller got.
    ids: BTreeMap<String, String>,
    /// These questions are in the answer from before the restart.
    known: BTreeSet<String>,
    steps: Vec<Step>,
    round: Option<Round>,
    /// The state of the answer before items that are not saved yet.
    held: Option<Held>,
}

impl<'a> Flow<'a> {
    pub(super) fn new(
        host: &'a Host,
        exchange: &'a Exchange,
        sink: &'a Sink,
        output: &'a mut Output,
        run: &'a mut HostedWorkflowRun,
    ) -> Self {
        let is_recovery = exchange.is_recovery;
        let (ids, known) = if is_recovery {
            let known = run.pending().into_keys().collect();
            (run.approvals().clone(), known)
        } else {
            Default::default()
        };
        Self {
            ids,
            known,
            steps: Vec::new(),
            round: None,
            held: None,
            host,
            exchange,
            sink,
            output,
            run,
        }
    }

    /// Runs the workflow to its end and saves the answer.
    pub(super) async fn go(&mut self) -> Result<End> {
        if !self.run.has_finished_answer() {
            let is_paused = self.events().await.map_err(|it| it.at("execution"))?;
            if is_paused {
                return Ok(End::Paused);
            }
        }
        if self.exchange.is_cancelled() {
            return Err(Failure::stopped());
        }
        let end = self.finish().await;
        end.map_err(|failure| failure.at("final output persistence"))
    }

    async fn finish(&mut self) -> Result<End> {
        if !self.steps.is_empty() || self.output.has_open_searches() {
            let round = self.now();
            self.save(&round, Last::Yes, true).await?;
        }
        if self.run.pending().is_empty() {
            self.output.drop_sources();
        }
        let reason = self.output.reason();
        let end = if self.output.asks_consent() || reason.is_some() {
            End::Incomplete(reason.map(str::to_owned))
        } else {
            End::Completed
        };
        let snapshot = snapshot::take(&self.output.answer, self.host.stored_output)?;
        self.run.commit(Some(snapshot)).await?;
        Ok(end)
    }

    /// After a failure: nothing that is not saved is in the answer. The tokens count, because somebody pays for them.
    pub(super) fn fail(&mut self) {
        if let Some(held) = self.held.take()
            && let Err(failure) = self.output.undo(held)
        {
            tracing::error!(
                error_type = failure.code(),
                "the notes of an answer are damaged"
            );
        }
        count(&std::mem::take(&mut self.steps), self.output);
    }

    /// Reads all events. True: the server ends, and the workflow goes on after its next start.
    async fn events(&mut self) -> Result<bool> {
        let stop = StopToken::new();
        let exchange = self.exchange;
        let events = self.run.start(|run| {
            let run = run
                .value(exchange.context.clone())
                .value(exchange.hosted_request());
            run.stop(&stop)
        });
        let mut events = events.await?;
        let ended = loop {
            match next(exchange, &stop, &mut events).await {
                None => break Ok(()),
                Some(Err(error)) => break Err(error),
                Some(Ok(event)) => self.event(event).await?,
            }
        };
        let round = self.round.take();
        let Err(error) = ended else {
            if let Some(round) = round {
                self.save(&round, Last::Yes, false).await?;
            }
            return Ok(false);
        };
        let was_stopped = exchange.is_stopped();
        if let Some(round) = round {
            let saved = self.save(&round, Last::AtEnd, false).await;
            if let Err(failure) = saved {
                if was_stopped {
                    return Err(failure);
                }
                // The reason of the end is the first error.
                let what = "Native workflow completed superstep persistence failed";
                if let Some(error) = failure.error() {
                    log_failure(&self.host.telemetry, what, error);
                }
            }
        }
        if !was_stopped {
            return Err(error.into());
        }
        if exchange.is_cancelled() {
            return Err(Failure::stopped());
        }
        if self.can_go_on() {
            return Ok(true);
        }
        Err(Failure::public(
            "The workflow stopped without a recoverable background pair.",
        ))
    }

    /// True when the next start of the server finds everything for the rest of the answer.
    fn can_go_on(&self) -> bool {
        let mode = self.exchange.mode;
        self.host.recovers && mode.background && mode.stored && self.run.snapshot().is_some()
    }

    async fn event(&mut self, event: WorkflowEvent) -> Result<()> {
        let is_start = matches!(event, WorkflowEvent::SuperstepStarted { .. });
        let is_end = matches!(event, WorkflowEvent::SuperstepCompleted { .. });
        let step = Step::of(event);
        let is_content = step
            .as_ref()
            .is_some_and(|step| !matches!(step, Step::Closed(_)));
        if (is_start || is_content)
            && let Some(round) = self.round.take()
        {
            self.save(&round, Last::No, false).await?;
        }
        match step {
            Some(Step::Asked(question)) if self.known.contains(&question.request_id) => {}
            // Without steps of this round there is nothing to count.
            Some(Step::Closed(_)) if self.steps.is_empty() => {}
            Some(step) => self.steps.push(step),
            None if is_end => self.round = Some(self.now()),
            None if is_start && self.run.is_stored() && self.run.snapshot().is_none() => {
                let snapshot = snapshot::take(&self.output.answer, self.host.stored_output)?;
                let checkpoint = self.run.checkpoint_id();
                self.run
                    .stage(snapshot, None, checkpoint.as_deref())
                    .await?;
            }
            None => {}
        }
        Ok(())
    }

    /// The workflow runs only while somebody reads its events, so the last checkpoint belongs to the last event.
    fn now(&self) -> Round {
        Round {
            checkpoint: self.run.checkpoint_id(),
            pending: self.run.pending(),
            is_at_end: self.run.is_at_end(),
        }
    }

    /// Writes the steps into the answer and saves it with the checkpoint of the round. Then the caller gets them.
    async fn save(&mut self, round: &Round, last: Last, ends_searches: bool) -> Result<()> {
        let is_final = match last {
            Last::No => false,
            Last::Yes => round.pending.is_empty(),
            Last::AtEnd => round.is_at_end,
        };
        self.held = Some(self.output.answer.hold());
        let mut ids = self.ids.clone();
        ids.retain(|_, question| round.pending.contains_key(question));
        let mut projection = Projection {
            output: self.output,
            origins: &self.host.origins,
            pending: &round.pending,
            ids,
        };
        projection.write(&self.steps, is_final)?;
        let ids = projection.ids;
        if ends_searches {
            self.output.close_all(false);
        } else {
            self.output.close(false);
        }
        if is_final {
            self.output.drop_sources();
        }
        self.output.save_usage();
        let snapshot = snapshot::take(&self.output.answer, self.host.stored_output)?;
        let saved = self
            .run
            .stage(snapshot, Some(ids.clone()), round.checkpoint.as_deref());
        saved.await?;
        self.held = None;
        self.output.answer.release();
        self.ids = ids;
        self.steps.clear();
        let closing = &self.exchange.closing;
        self.sink.flush(&mut self.output.answer, closing).await;
        Ok(())
    }
}

/// The next event. When the caller leaves or the server ends, the run stops in order.
async fn next(
    exchange: &Exchange,
    stop: &StopToken,
    events: &mut WorkflowEvents,
) -> Option<Outcome<WorkflowEvent>> {
    if !stop.is_stopped() {
        tokio::select! {
            biased;
            event = events.next() => return event,
            _ = exchange.stop.stopped() => stop.stop("the caller left"),
            _ = exchange.closing.stopped() => stop.stop("the server ends"),
        }
    }
    events.next().await
}
