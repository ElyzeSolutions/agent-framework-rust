//! Runs what the answers of a person and of the host released, and gives the results to the caller and to the model.

use agent_framework_core::types::{ChatResponse, Content, Error, Message, Result, Role};
use agent_framework_core::{Session, ToolRunner};

use super::Start;
use super::decide::{Decision, Part, Unit};
use super::rewrite::Rewrite;
use super::store::{Held, store_more_requests};
use crate::RunEnd;
use crate::batch::classify::{Sorted, approval_request, classify, find, pause};
use crate::batch::gates::ask_released;
use crate::batch::result::NoResult;
use crate::batch::{Done, Executable, Slot, Step, result};
use crate::contents::{give_id, name_of};
use crate::drive::Out;
use crate::fold::{by_role, is_waiting, update};
use crate::recovery::has_waiting;
use crate::run::Run;

/// The steps of all units, in one batch.
struct Plan {
    steps: Vec<Step>,
    /// For each step: its unit, and whether the caller knows the part already.
    owners: Vec<(usize, bool)>,
    held: Held,
}

/// What came out of the batch.
struct Outcome {
    /// What the caller does not know yet.
    new: Vec<Content>,
    /// Everything, also the results of the host.
    all: Vec<Content>,
    /// The results for the model, for each unit.
    by_unit: Vec<Vec<Content>>,
    /// A tool ended the run.
    is_ended: bool,
}

impl Run {
    /// Runs the released calls. The record of the session does not have them any more, so nothing can run them again.
    pub(super) async fn run_decided(
        &mut self,
        session: &Session,
        decision: Decision,
        mut rewrite: Rewrite,
        out: &Out,
    ) -> Result<Start> {
        let Decision {
            units,
            rest,
            saved_input,
            ..
        } = decision;
        self.tell_rejected(session, &units);
        self.keep_waited(saved_input, known_results(&units));
        // A service that keeps the conversation has the calls already.
        let has_calls = self.service_conversation().is_some();
        let calls = std::mem::take(&mut rewrite.missing_calls);
        let calls = if has_calls { Vec::new() } else { calls };
        self.kept.recall(calls.iter().flatten());
        let places: Vec<usize> = units.iter().map(|unit| unit.place.0).collect();
        let plan = match self.sort_deferred(&units) {
            Ok(sorted) => self.plan(units, sorted),
            Err(error) => {
                let slots = stopped(units, &error);
                return Err(self.abort_replay(slots, error).await);
            }
        };
        let done = self.execute(plan.steps, out).await;
        if let Some(error) = done.failure {
            return Err(self.abort_replay(done.calls, error).await);
        }
        self.budget.tool_calls = self.budget.tool_calls.saturating_add(done.count_ran());
        let mut outcome = Outcome::of(done, plan.owners, places.len());
        let mut calls = calls.into_iter();
        let by_unit = std::mem::take(&mut outcome.by_unit).into_iter();
        let by_unit = by_unit.map(|results| {
            let calls = calls.next().unwrap_or_default();
            calls.into_iter().chain(results).collect()
        });
        rewrite.inserts = places.into_iter().zip(by_unit).collect();
        rewrite.apply(&mut self.conversation);
        let is_pause = !rest.is_empty() || outcome.new.iter().any(is_waiting);
        if is_pause || outcome.is_ended {
            let end = self
                .end_here(session, outcome, rest, plan.held, out)
                .await?;
            return Ok(Start::End(end));
        }
        self.go_on(outcome, out).await?;
        Ok(Start::Go)
    }

    fn tell_rejected(&self, session: &Session, units: &[Unit]) {
        let parts = units.iter().flat_map(|unit| &unit.parts);
        let rejected = parts.filter_map(|part| match part {
            Part::Rejected(_, request_id) => Some(request_id.as_str()),
            _ => None,
        });
        let rejected: Vec<&str> = rejected.collect();
        if rejected.is_empty() {
            return;
        }
        for middleware in &self.setup.tool_middleware {
            middleware.on_rejected(session, &rejected);
        }
    }

    /// Something waits, or a tool ended the run. Then the model gets no request.
    async fn end_here(
        &mut self,
        session: &Session,
        outcome: Outcome,
        rest: Vec<Content>,
        held: Held,
        out: &Out,
    ) -> Result<RunEnd> {
        let is_pause = !rest.is_empty() || outcome.new.iter().any(is_waiting);
        let requests = outcome.new.iter();
        let requests = requests.filter(|content| content.as_approval_request().is_some());
        let requests: Vec<Content> = requests.cloned().collect();
        let mut all = outcome.all;
        all.extend_from_slice(&rest);
        let mut shown = outcome.new;
        shown.extend(rest);
        let groups = by_role(shown);
        let mut response = response_of(&groups);
        self.record_batch(&response)?;
        if held.is_empty() {
            store_more_requests(session, &requests)?;
        } else {
            self.store_requests(&response, &held)?;
            self.keep_budget(session);
        }
        self.arrange_input();
        let input = self.conversation.entries().iter();
        let input: Vec<Message> = input.map(|entry| Message::clone(&entry.message)).collect();
        let settled = if self.service_conversation().is_some() && has_waiting(all.iter()) {
            // No history has the results of the host, and the service cannot get them yet.
            self.store_finished(&all, &held, Some(&input))?;
            None
        } else {
            self.settle_end(&mut response, 0, &held, Some(input), outcome.is_ended)
                .await?
        };
        self.accept_last(response);
        self.announce_session().await?;
        if let Some(settled) = settled {
            self.show(settled, out).await;
        }
        for (role, contents) in groups {
            self.show(update(role, contents), out).await;
        }
        Ok(if is_pause {
            RunEnd::Paused
        } else {
            RunEnd::EndedByTool
        })
    }

    /// The model gets the results next.
    async fn go_on(&mut self, outcome: Outcome, out: &Out) -> Result<()> {
        let results = outcome.new.iter();
        let results = results.filter(|content| content.as_function_result().is_some());
        let results: Vec<Content> = results.cloned().collect();
        let has_error = results.iter().any(|content| {
            let result = content.as_function_result();
            result.is_some_and(|result| result.exception.is_some())
        });
        let groups = by_role(outcome.new);
        let response = response_of(&groups);
        self.record_batch(&response)?;
        self.failed_batches = if has_error {
            self.failed_batches + 1
        } else {
            0
        };
        self.fresh_results = results;
        self.made
            .extend(response.messages.into_iter().map(std::sync::Arc::new));
        self.announce_session().await?;
        for (role, contents) in groups {
            self.show(update(role, contents), out).await;
        }
        Ok(())
    }

    /// Decides again about the calls that waited for the host, because the tools can be others now. The answer is for each unit.
    fn sort_deferred(&self, units: &[Unit]) -> Result<Vec<Sorted>> {
        let sort = |unit: &Unit| {
            let deferred = unit.parts.iter().filter_map(|part| match part {
                Part::Deferred(call) => Some(call.clone()),
                _ => None,
            });
            let deferred: Vec<Content> = deferred.collect();
            if deferred.is_empty() || self.has_no_tool_choice() {
                return Ok(Sorted::default());
            }
            classify(deferred, self)
        };
        units.iter().map(sort).collect()
    }

    /// The steps of all parts, in order.
    fn plan(&self, units: Vec<Unit>, sorted: Vec<Sorted>) -> Plan {
        let mut plan = Plan {
            steps: Vec::new(),
            owners: Vec::new(),
            held: Held::default(),
        };
        for (number, (unit, sorted)) in units.into_iter().zip(sorted).enumerate() {
            if !sorted.held.is_empty() {
                plan.held = sorted.held;
            }
            let mut deferred = sorted.steps.into_iter();
            for part in unit.parts {
                let is_known = matches!(part, Part::Known { .. });
                let step = match part {
                    Part::Deferred(call) => deferred
                        .next()
                        .unwrap_or_else(|| Step::Show(result::limited(&call, "deferred"))),
                    part => self.step_of(part),
                };
                plan.steps.push(step);
                plan.owners.push((number, is_known));
            }
        }
        plan
    }

    /// Looks for the tool with the name in the record, among the tools of today.
    fn step_of(&self, part: Part) -> Step {
        let (call, approval) = match part {
            Part::Known { result, .. } => return Step::Known(result),
            Part::Rejected(call, _) => return Step::Show(result::rejected(&call)),
            Part::Approved(call, request_id) => (call, Some(request_id)),
            Part::Hidden(call) | Part::Deferred(call) => (call, None),
        };
        if self.has_no_tool_choice() {
            return Step::Show(result::limited(&call, "approved"));
        }
        let name = name_of(&call);
        let tool = find(name, &self.tools.snapshot());
        let host_tool = find(name, &self.setup.config.host_tools);
        let known = || tool.iter().chain(&host_tool);
        // Nobody approved this call. It ran beside others, and its tool got a new rule since then.
        if approval.is_none() && known().any(|tool| tool.spec().needs_approval) {
            return Step::Show(approval_request(call, known().next()));
        }
        let is_for_host = tool
            .as_ref()
            .is_some_and(|tool| matches!(tool.runner(), ToolRunner::Host));
        if host_tool.is_some() || is_for_host {
            return ask_released(&call, self, approval).unwrap_or_else(|| Step::Show(pause(call)));
        }
        Step::Run(Executable {
            call,
            tool,
            approval,
        })
    }
}

/// The calls of a batch that stopped before its start.
fn stopped(units: Vec<Unit>, error: &Error) -> Vec<Slot> {
    let slot = |part| match part {
        Part::Approved(call, _) | Part::Hidden(call) | Part::Deferred(call) => {
            let contents = vec![result::none(&call, NoResult::Unknown(error.message()))];
            Slot::finished(call, contents)
        }
        Part::Rejected(call, _) => {
            let contents = vec![result::rejected(&call)];
            Slot::finished(call, contents)
        }
        Part::Known { result, .. } => Slot::known(result),
    };
    let parts = units.into_iter().flat_map(|unit| unit.parts);
    parts.map(slot).collect()
}

/// The results that waited with a batch.
fn known_results(units: &[Unit]) -> Vec<Content> {
    let parts = units.iter().flat_map(|unit| &unit.parts);
    let known = parts.filter_map(|part| match part {
        Part::Known { result, .. } => Some(result.clone()),
        _ => None,
    });
    known.collect()
}

fn response_of(groups: &[(Role, Vec<Content>)]) -> ChatResponse {
    let messages = groups.iter().cloned();
    let messages = messages.map(|(role, contents)| Message::new(role, contents));
    ChatResponse::new(messages.collect())
}

impl Outcome {
    fn of(done: Done, owners: Vec<(usize, bool)>, units: usize) -> Self {
        let mut outcome = Self {
            new: Vec::new(),
            all: Vec::new(),
            by_unit: vec![Vec::new(); units],
            is_ended: done.is_ended(),
        };
        for ((unit, is_known), contents) in owners.into_iter().zip(ids_kept(done)) {
            let results = contents
                .iter()
                .filter(|content| content.as_function_result().is_some() || is_known);
            if let Some(unit) = outcome.by_unit.get_mut(unit) {
                unit.extend(results.cloned());
            }
            outcome.all.extend(contents.iter().cloned());
            if !is_known {
                outcome.new.extend(contents);
            }
        }
        outcome
    }
}

/// The parts of each call. A result always gets the framework id of its call here: the next run finds its call with it.
fn ids_kept(done: Done) -> impl Iterator<Item = Vec<Content>> {
    done.calls.into_iter().map(|slot| {
        let id = crate::contents::id_of(&slot.call).map(str::to_owned);
        let is_call = slot.call.as_function_call().is_some();
        let mut contents = slot.ended.map_or_default(|ended| ended.contents);
        for content in contents.iter_mut().filter(|_| is_call) {
            give_id(content, id.as_deref());
        }
        contents
    })
}
