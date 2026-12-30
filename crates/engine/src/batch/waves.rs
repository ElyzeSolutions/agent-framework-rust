//! Runs the calls of a batch: side by side, or alone when a tool or the settings ask for it.

use agent_framework_core::types::{Content, Error, Result};
use agent_framework_core::{Execution, RunEvent, Tool, ToolContext, ToolStatus};
use futures_util::StreamExt as _;
use futures_util::future::{Either, select};
use futures_util::stream::FuturesUnordered;

use super::one_call::{Scope, Track, one_call};
use super::{After, Done, Ended, Executable, Slot, Step, result};
use crate::run::{Run, stopped};

/// A call with its place in the batch.
type Placed = (usize, Executable);

impl Run {
    /// Runs a batch. The results have the order of the model. The ends of the calls can have any order.
    pub(crate) async fn execute(&mut self, steps: Vec<Step>) -> Done {
        let mut calls = Vec::with_capacity(steps.len());
        let mut waiting: Vec<Placed> = Vec::new();
        for (place, step) in steps.into_iter().enumerate() {
            calls.push(match step {
                Step::Show(content) => shown(content),
                Step::Run(executable) => {
                    let call = executable.call.clone();
                    waiting.push((place, executable));
                    Slot::waiting(call)
                }
            });
        }
        if waiting.is_empty() {
            return Done {
                calls,
                failure: None,
            };
        }
        let scope = Scope {
            setup: &self.setup,
            context: self.tool_context(),
        };
        let tracks: Vec<Track> = calls.iter().map(|_| Track::default()).collect();
        let mut failure = self
            .refuse_calls_without_place(&mut waiting, &mut calls)
            .await;
        if failure.is_none() {
            failure = self.open_batch(&waiting).err();
        }
        if failure.is_none() {
            failure = run_waves(&scope, waiting, &tracks).await;
        }
        for (slot, track) in calls.iter_mut().zip(tracks) {
            let (ended, is_uncertain) = track.into_parts();
            slot.is_uncertain = is_uncertain;
            if ended.is_some() {
                slot.ended = ended;
            }
        }
        // Each started call gets its end, also when the batch stopped.
        for slot in calls.iter().filter(|slot| slot.is_uncertain) {
            let event = ended_event(&slot.call, ToolStatus::Uncertain);
            if let Err(error) = self.setup.observe(event).await {
                failure.get_or_insert(error);
            }
        }
        Done { calls, failure }
    }

    fn tool_context(&self) -> ToolContext {
        ToolContext {
            session: self.setup.session().cloned(),
            values: self.setup.values.clone(),
            run_id: std::sync::Arc::clone(&self.setup.id),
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
            slot.ended = Some(Ended {
                contents: vec![result::no_place(&slot.call)],
                after: After::Next,
                counts: false,
            });
            if let Err(error) = self.announce_refusal(&slot.call).await {
                return Some(error);
            }
        }
        None
    }

    async fn announce_refusal(&self, call: &Content) -> Result<()> {
        self.setup
            .observe(super::one_call::started_event(call))
            .await?;
        let event = ended_event(call, ToolStatus::Refused);
        self.setup.observe(event).await
    }
}

/// True when a call takes a place under the limit of tool calls.
pub(super) fn counts(tool: Option<&Tool>) -> bool {
    tool.is_none_or(|tool| tool.spec().counts)
}

/// Runs all waves. The answer is the reason why the batch stopped before its end.
async fn run_waves(scope: &Scope<'_>, waiting: Vec<Placed>, tracks: &[Track]) -> Option<Error> {
    let mut waiting = waiting.into_iter().peekable();
    while waiting.peek().is_some() {
        if let Err(error) = scope.setup.check_stop() {
            return Some(error);
        }
        let wave = next_wave(&mut waiting, scope.setup.config.is_parallel);
        let mut running: FuturesUnordered<_> = wave
            .into_iter()
            .filter_map(|(place, executable)| {
                let track = tracks.get(place)?;
                Some(one_call(scope, executable, track))
            })
            .collect();
        loop {
            let stop = std::pin::pin!(scope.setup.stop.stopped());
            // A call that ends in the same moment as the stop keeps its result, because the calls come first.
            match select(running.next(), stop).await {
                Either::Left((Some(None), _)) => {}
                // This drops the other calls. They end at their next await point.
                Either::Left((Some(Some(error)), _)) => return Some(error),
                Either::Left((None, _)) => break,
                Either::Right((reason, _)) => return Some(stopped(&reason)),
            }
        }
    }
    None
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
    RunEvent::ToolEnded {
        id: crate::contents::id_of(call).unwrap_or_default().to_owned(),
        status,
        duration: std::time::Duration::ZERO,
    }
}

/// A part that goes to the caller without a run.
fn shown(content: Content) -> Slot {
    let request = content.as_approval_request();
    let call = request.map_or_else(
        || content.clone(),
        |request| (*request.function_call).clone(),
    );
    Slot {
        ended: Some(Ended {
            contents: vec![content],
            after: After::Next,
            counts: false,
        }),
        ..Slot::waiting(call)
    }
}
