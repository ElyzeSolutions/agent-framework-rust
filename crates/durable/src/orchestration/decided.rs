//! A turn that can wait for a person, for days.

use std::time::Duration;

use agent_framework_core::ChatOptions;
use agent_framework_core::types::{ContentKind, Message};
use chrono::{DateTime, TimeDelta, Utc};
use durabletask::task_registry::Orchestration;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::agent::{OrchestratedAgent, now};
use super::decision::{CANCEL, DECISION, OpenRequest, Waiting};
use crate::client::RunAnswer;
use crate::entity::STOPPED;
use crate::request::DurableRunRequest;
use crate::session::DurableSession;
use crate::time;

/// The scheduler counts a time in nanoseconds, and a longer one does not fit.
const LONGEST: Duration = Duration::from_hours(100 * 365 * 24);

/// How long a run waits for a person, and what comes then.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Decisions {
    /// The time for all decisions about one answer. Default: 7 days.
    pub wait: Duration,
    /// What happens after it.
    pub after: AfterWait,
}

impl Default for Decisions {
    fn default() -> Self {
        Self {
            wait: Duration::from_hours(7 * 24),
            after: AfterWait::default(),
        }
    }
}

/// What happens when nobody decided in time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AfterWait {
    /// All open requests get a no, and the agent goes on with that.
    #[default]
    Reject,
    /// The run ends. The requests stay open in the conversation.
    End,
}

/// How a run with decisions ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum DecidedEnd {
    /// The agent gave an answer without an open request.
    Answered,
    /// Somebody sent [`CANCEL`], or stopped the turn. The requests stay open in the conversation.
    Cancelled,
    /// Nobody decided in time, with [`AfterWait::End`].
    Expired,
}

/// The end of a run with decisions.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct DecidedRun {
    /// How it ended.
    pub end: DecidedEnd,
    /// The last answer of the agent.
    pub answer: RunAnswer,
}

/// The custom status of an orchestration that waits for a person. It has no text of the conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct RunStatus {
    /// `running` while the agent works, and `waiting` while a person must decide.
    pub phase: String,
    /// The address of the conversation.
    pub session: String,
    /// The id of the turn that works, or that has the open requests.
    pub turn: String,
    /// The open requests.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requests: Vec<OpenRequest>,
    /// The end of the time for a decision, in ISO 8601.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
}

impl OrchestratedAgent {
    /// Runs one turn, and after each open request waits for a [`Decision`](super::Decision) and goes on.
    ///
    /// The orchestration gets each decision as the event [`DECISION`], and its custom status is a [`RunStatus`]. No worker is held
    /// while a person thinks. The first valid decision for a request counts, and all others have no effect. The agent goes on after
    /// the last open request has its decision.
    ///
    /// The scheduler keeps the decisions in the history of the orchestration.
    ///
    /// # Errors
    ///
    /// As for [`Self::ask`]. Send the error on with `?`.
    pub fn ask_with_decisions(
        &self,
        context: &mut Orchestration<'_, '_>,
        request: &DurableRunRequest,
        session: &DurableSession,
        decisions: Decisions,
    ) -> anyhow::Result<DecidedRun> {
        let mut request = request.clone();
        loop {
            match self.round(context, &mut request, session, decisions)? {
                Round::End(run) => return Ok(*run),
                Round::Next(decided) => {
                    let next = self.request(context, &[decided], ChatOptions::default())?;
                    request = follow(request, next);
                }
            }
        }
    }

    /// One turn, and the time until each of its open requests has a decision.
    pub(super) fn round(
        &self,
        context: &mut Orchestration<'_, '_>,
        request: &mut DurableRunRequest,
        session: &DurableSession,
        decisions: Decisions,
    ) -> anyhow::Result<Round> {
        request.wait_for_response = true;
        let address = session.address()?.map(|address| address.to_string());
        let address = address.unwrap_or_default();
        let status = |phase: &str, requests, end: Option<DateTime<Utc>>| {
            json!(RunStatus {
                phase: phase.to_owned(),
                session: address.clone(),
                turn: request.correlation_id.clone(),
                requests,
                expires_at: end.map(time::write),
            })
        };
        context
            .context
            .set_status(status("running", Vec::new(), None));
        let answer = self.ask(context, request, session)?;
        let requests = answer.response.user_input_requests();
        let mut waiting = Waiting::new(&request.correlation_id, requests)?;
        let end = if is_stopped(&answer) {
            Some(DecidedEnd::Cancelled)
        } else if waiting.open().next().is_none() {
            Some(DecidedEnd::Answered)
        } else {
            wait(context, &mut waiting, decisions, status)?
        };
        Ok(match end {
            Some(end) => Round::End(Box::new(DecidedRun { end, answer })),
            None => Round::Next(waiting.into_message()),
        })
    }
}

/// Somebody stopped the turn while the agent worked.
fn is_stopped(answer: &RunAnswer) -> bool {
    let has_failed = (answer.response.additional_properties)
        .get("durable_status")
        .is_some_and(|status| status == "error");
    let mut contents = answer
        .response
        .messages
        .iter()
        .flat_map(|one| &one.contents);
    has_failed
        && contents.any(|content| match &content.kind {
            ContentKind::Error(error) => error.error_code.as_deref() == Some(STOPPED),
            _ => false,
        })
}

/// What comes after one turn of a run with decisions.
pub(super) enum Round {
    /// The run ended.
    End(Box<DecidedRun>),
    /// The agent must go on with these decisions.
    Next(Message),
}

/// The next request of a run. The options of the caller are for the whole run.
pub(super) fn follow(last: DurableRunRequest, next: DurableRunRequest) -> DurableRunRequest {
    DurableRunRequest {
        options: last.options,
        response_format: last.response_format,
        enable_tool_calls: last.enable_tool_calls,
        answer_as: last.answer_as,
        ..next
    }
}

/// Waits until each request has its decision. `Some`: the run ends here.
fn wait(
    context: &mut Orchestration<'_, '_>,
    waiting: &mut Waiting,
    decisions: Decisions,
    status: impl Fn(&str, Vec<OpenRequest>, Option<DateTime<Utc>>) -> Value,
) -> anyhow::Result<Option<DecidedEnd>> {
    let start = now(context)?;
    let wait = TimeDelta::from_std(decisions.wait.min(LONGEST)).unwrap_or(TimeDelta::MAX);
    let end = start
        .checked_add_signed(wait)
        .unwrap_or(DateTime::<Utc>::MAX_UTC);
    loop {
        let open: Vec<_> = waiting.open().cloned().collect();
        if open.is_empty() {
            return Ok(None);
        }
        context
            .context
            .set_status(status("waiting", open, Some(end)));
        let rest = (end - now(context)?).to_std().unwrap_or_default();
        match context.context.wait_any_event(&[DECISION, CANCEL], rest)? {
            Some((0, event)) => {
                if let Err(reason) = waiting.decide(event)
                    && !context.context.is_replaying()
                {
                    // Safe in a log: `reason` is an enum without any text.
                    tracing::warn!(
                        ?reason,
                        run = context.context.instance_id,
                        "a decision does not count"
                    );
                }
            }
            Some(_) => return Ok(Some(DecidedEnd::Cancelled)),
            None if decisions.after == AfterWait::End => return Ok(Some(DecidedEnd::Expired)),
            None => waiting.refuse("Nobody decided in time."),
        }
    }
}
