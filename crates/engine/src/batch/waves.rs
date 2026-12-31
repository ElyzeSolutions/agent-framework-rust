//! Runs the calls of a batch: side by side, or alone when a tool or the settings ask for it.

use std::sync::Arc;

use agent_framework_core::types::{Content, Error, Result};
use agent_framework_core::{Execution, RunEvent, Tool, ToolContext, ToolStatus};
use futures_util::future::{Either, select};
use tokio::task::JoinSet;
use tracing::Instrument as _;

use super::one_call::{Scope, Track, one_call};
use super::progress::{self, Follower};
use super::{Done, Executable, Slot, Step, result};
use crate::drive::Out;
use crate::run::{Run, stopped};

/// A call with its place in the batch.
type Placed = (usize, Executable);

impl Run {
    /// Runs a batch. The results have the order of the model. The ends of the calls can have any order.
    pub(crate) async fn execute(&mut self, steps: Vec<Step>, out: &Out) -> Done {
        let mut calls = Vec::with_capacity(steps.len());
        let mut waiting: Vec<Placed> = Vec::new();
        let mut answered = Vec::new();
        for (place, step) in steps.into_iter().enumerate() {
            calls.push(match step {
                Step::Show(content) => shown(content),
                Step::Known(result) => Slot::known(result),
                Step::Answered(one) => {
                    let status = if one.is_refused {
                        ToolStatus::Refused
                    } else {
                        ToolStatus::Completed
                    };
                    answered.push((place, status));
                    Slot::finished(one.call, vec![one.result])
                }
                Step::Wait(call) => Slot::finished(call, Vec::new()),
                Step::Run(executable) => {
                    let call = executable.call.clone();
                    waiting.push((place, executable));
                    Slot::waiting(call)
                }
            });
        }
        // It stands before the first `await`. The answers of a person are used up now, so a drop must not lose their calls.
        let opened = self.open_batch(&calls);
        if (waiting.is_empty() && answered.is_empty()) || opened.is_err() {
            return Done {
                calls,
                failure: opened.err(),
            };
        }
        let scope = Arc::new(Scope {
            setup: Arc::clone(&self.setup),
            context: self.tool_context(),
        });
        let tracks: Vec<Arc<Track>> = calls.iter().map(|_| Arc::default()).collect();
        let mut failure = self.announce_session().await.err();
        if failure.is_none() {
            failure = self.announce_answered(&answered, &calls).await.err();
        }
        if failure.is_none() {
            failure = self
                .refuse_calls_without_place(&mut waiting, &mut calls)
                .await;
        }
        if failure.is_none() {
            let followers = self.followers(&waiting, &tracks);
            failure = run_and_show(run_waves(&scope, waiting, &tracks), followers, out).await;
        }
        let mut open = Vec::new();
        for (slot, track) in calls.iter_mut().zip(tracks) {
            let (ended, status) = track.take();
            slot.is_uncertain = status == Some(ToolStatus::Uncertain);
            open.extend(status.map(|status| ended_event(&slot.call, status)));
            if ended.is_some() {
                slot.ended = ended;
            }
        }
        // Each started call gets its end, also when the batch stopped.
        for event in open {
            if let Err(error) = self.setup.observe(event).await {
                failure.get_or_insert(error);
            }
        }
        Done { calls, failure }
    }

    /// Without a reader of updates, nobody follows the calls.
    fn followers(&self, waiting: &[Placed], tracks: &[Arc<Track>]) -> Vec<Follower> {
        if !self.setup.has_updates() {
            return Vec::new();
        }
        let calls = waiting.iter().filter_map(|(place, executable)| {
            let track = tracks.get(*place)?;
            Some(Follower::new(&executable.call, &track.progress))
        });
        calls.collect()
    }

    pub(super) fn tool_context(&self) -> ToolContext {
        ToolContext {
            session: self.setup.session().cloned(),
            values: self.setup.values.clone(),
            run_id: Arc::clone(&self.setup.id),
            tools: self.tools.clone(),
            control: self.setup.control.clone(),
            stop: self.setup.stop.clone(),
            deadline: self.deadline(),
            ..ToolContext::default()
        }
    }

    /// Under an exact limit, the calls get their places in the order of the model, before the first one starts. A call without a
    /// place gets a result that says so.
    async fn refuse_calls_without_place(
        &self,
        waiting: &mut Vec<Placed>,
        calls: &mut [Slot],
    ) -> Option<Error> {
        let limits = &self.setup.limits;
        let limit = limits.tool_calls.filter(|_| limits.is_exact)?.get();
        let mut free = limit.saturating_sub(self.budget.tool_calls);
        let mut refused = Vec::new();
        waiting.retain(|(place, executable)| {
            if !counts(executable.tool.as_ref()) {
                return true;
            }
            let has_place = free > 0;
            free = free.saturating_sub(1);
            if !has_place {
                refused.push(*place);
            }
            has_place
        });
        for place in refused {
            let Some(slot) = calls.get_mut(place) else {
                continue;
            };
            let refusal = vec![result::no_place(&slot.call)];
            *slot = Slot::finished(slot.call.clone(), refusal);
            if let Err(error) = self.announce(&slot.call, ToolStatus::Refused).await {
                return Some(error);
            }
        }
        None
    }

    async fn announce_answered(
        &self,
        answered: &[(usize, ToolStatus)],
        calls: &[Slot],
    ) -> Result<()> {
        for (place, status) in answered {
            if let Some(slot) = calls.get(*place) {
                self.announce(&slot.call, *status).await?;
            }
        }
        Ok(())
    }

    /// The start and the end of a call that did not run.
    async fn announce(&self, call: &Content, status: ToolStatus) -> Result<()> {
        let event = super::one_call::started_event(call);
        let started = self.setup.observe(event).await;
        let ended = self.setup.observe(ended_event(call, status)).await;
        started.and(ended)
    }
}

/// True when a call takes a place under the limit of tool calls.
pub(super) fn counts(tool: Option<&Tool>) -> bool {
    tool.is_none_or(|tool| tool.spec().counts)
}

/// Runs the waves and shows the progress of their calls beside them. After a good end, the reader gets the last values first: the
/// results come behind them.
async fn run_and_show(
    waves: impl Future<Output = Option<Error>>,
    followers: Vec<Follower>,
    out: &Out,
) -> Option<Error> {
    let waves = std::pin::pin!(waves);
    let shown = std::pin::pin!(progress::show(followers, out));
    match select(waves, shown).await {
        Either::Left((None, shown)) => {
            shown.await;
            None
        }
        Either::Left((failure, _)) => failure,
        Either::Right(((), waves)) => waves.await,
    }
}

/// Runs all waves. The answer is the reason why the batch stopped before its end.
///
/// Each call has a task of its own. So a tool goes on when the reader of the stream is slow, and its result is kept at once. A drop of
/// the run ends all tasks at their next await point.
async fn run_waves(
    scope: &Arc<Scope>,
    waiting: Vec<Placed>,
    tracks: &[Arc<Track>],
) -> Option<Error> {
    let mut waiting = waiting.into_iter().peekable();
    while waiting.peek().is_some() {
        if let Err(error) = scope.setup.check_stop() {
            return Some(error);
        }
        let wave = next_wave(&mut waiting, scope.setup.config.is_parallel);
        let mut running = JoinSet::new();
        for (place, executable) in wave {
            if let Some(track) = tracks.get(place) {
                let call = one_call(Arc::clone(scope), executable, Arc::clone(track));
                running.spawn(call.in_current_span());
            }
        }
        if let Some(error) = wait_for_wave(scope, &mut running).await {
            // The other calls end at their next await point. Nothing of the batch works any more when the run goes on.
            running.shutdown().await;
            return Some(error);
        }
    }
    None
}

/// Waits until all calls ended. The answer is the reason why the others must stop.
async fn wait_for_wave(scope: &Scope, running: &mut JoinSet<Option<Error>>) -> Option<Error> {
    loop {
        let next = std::pin::pin!(running.join_next());
        let stop = std::pin::pin!(scope.setup.stop.stopped());
        match select(next, stop).await {
            Either::Left((Some(Ok(None)), _)) => {}
            Either::Left((Some(Ok(Some(error))), _)) => return Some(error),
            Either::Left((Some(Err(error)), _)) => return Some(Error::other(error)),
            Either::Left((None, _)) => return None,
            Either::Right((reason, _)) => return Some(stopped(&reason)),
        }
    }
}

/// The next calls that may run side by side. An exclusive tool waits for all calls before it, and the calls after it wait for it.
fn next_wave(
    waiting: &mut std::iter::Peekable<std::vec::IntoIter<Placed>>,
    is_parallel: bool,
) -> Vec<Placed> {
    let is_alone = |(_, executable): &Placed| {
        let spec = executable.tool.as_ref().map(Tool::spec);
        !is_parallel || spec.is_some_and(|spec| spec.execution == Execution::Exclusive)
    };
    let mut wave: Vec<Placed> = waiting.next().into_iter().collect();
    if wave.first().is_some_and(is_alone) {
        return wave;
    }
    while let Some(next) = waiting.next_if(|next| !is_alone(next)) {
        wave.push(next);
    }
    wave
}

fn ended_event(call: &Content, status: ToolStatus) -> RunEvent {
    let id = crate::contents::id_of(call).unwrap_or_default();
    RunEvent::tool_ended(id, status, std::time::Duration::ZERO)
}

/// A part that goes to the caller without a run.
fn shown(content: Content) -> Slot {
    let request = content.as_approval_request();
    let call = request.map_or_else(
        || content.clone(),
        |request| (*request.function_call).clone(),
    );
    Slot::finished(call, vec![content])
}
