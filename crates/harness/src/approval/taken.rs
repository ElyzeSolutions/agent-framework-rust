//! What a round got from the session, until it is clear that the round used it.

use std::collections::HashSet;

use agent_framework_agent::KeptQuestion;
use agent_framework_core::StopToken;
use agent_framework_core::telemetry::log_text;
use agent_framework_core::types::{Content, Error, ErrorKind, Message, Result, Role};
use agent_framework_engine::{is_stopped_by_person, pending_approval_ids};

use super::state::{State, answer_id, request_id};

/// The requests that some answers belong to.
pub(super) struct Asked<'a> {
    requests: HashSet<&'a str>,
    calls: HashSet<&'a str>,
}

impl<'a> Asked<'a> {
    pub(super) fn of(answers: &'a [Content]) -> Self {
        let bodies = answers.iter().filter_map(Content::as_approval_response);
        let calls = bodies.filter_map(|body| framework_id(body.function_call.as_deref()?));
        // An empty id would fit each part that is no request.
        let ids = answers.iter().map(answer_id).filter(|id| !id.is_empty());
        Self {
            requests: ids.collect(),
            calls: calls.collect(),
        }
    }

    /// True when the message has one of the requests, or its call.
    pub(super) fn is_in(&self, message: &Message) -> bool {
        message.contents.iter().any(|content| {
            let call = content
                .as_approval_request()
                .map_or(content, |request| &request.function_call);
            self.requests.contains(request_id(content))
                || framework_id(call).is_some_and(|id| self.calls.contains(id))
        })
    }
}

/// The id that the framework gave a call. A provider can use its `call_id` again.
fn framework_id(call: &Content) -> Option<&str> {
    call.as_function_call()?.id.as_deref()
}

/// The answers of a person, and what stood beside them.
pub(super) struct Taken {
    state: State,
    answers: Vec<Content>,
    input: Vec<Message>,
    /// Says whether the agent keeps the input of a stopped run itself. `None`: it does not say it.
    agent: Option<KeptQuestion>,
    /// The run has an error, and nobody stopped it.
    is_failed: bool,
}

impl Taken {
    pub(super) fn new(
        state: State,
        answers: Vec<Content>,
        input: Vec<Message>,
        agent: Option<KeptQuestion>,
    ) -> Self {
        Self {
            state,
            answers,
            input,
            agent,
            is_failed: false,
        }
    }

    /// The input of the round. No service takes another message between a call and its result, so the answers stand first. A caller that
    /// sends the whole conversation also sends the calls: then the answers stand directly behind them. Before them, they would count as
    /// answers of an older round.
    pub(super) fn messages(&self, mut new: Vec<Message>) -> Vec<Message> {
        let mut messages = Vec::with_capacity(self.input.len() + new.len() + 1);
        messages.extend_from_slice(&self.input);
        messages.append(&mut new);
        if !self.answers.is_empty() {
            let asked = Asked::of(&self.answers);
            let last = messages.iter().rposition(|message| asked.is_in(message));
            let place = last.map_or(0, |place| place + 1);
            messages.insert(place, Message::new(Role::USER, self.answers.clone()));
        }
        messages
    }

    /// The round has an answer to the input, so the input does not come back.
    pub(super) fn is_answered(&mut self) {
        self.input.clear();
    }

    /// The round has an error. When somebody refused the request itself, the same input would make each later run fail too.
    pub(super) fn has_failed(&mut self, error: &Error, stop: &StopToken) {
        if is_stopped_by_person(stop) {
            return;
        }
        self.is_failed = true;
        let is_refused = matches!(
            error.kind(),
            ErrorKind::ChatClientInvalidRequest
                | ErrorKind::ChatClientContentFilter
                | ErrorKind::AgentContentFilter
                | ErrorKind::MiddlewareFailure
        );
        if is_refused && !self.input.is_empty() {
            tracing::warn!(
                "a run was refused; what stood beside the approval responses does not come again"
            );
            self.input.clear();
        }
    }

    /// A run that broke before it used the answers must not lose the word of a person. When the agent has a part of the input in its own
    /// record, it knows the part by its marks and does not take it a second time.
    fn give_back(&mut self) -> Result<()> {
        let waiting = pending_approval_ids(&self.state.session)?;
        self.answers
            .retain(|answer| waiting.contains(answer_id(answer)));
        let is_kept = |agent: &KeptQuestion| agent.stays_after_stop();
        if !self.is_failed && self.agent.as_ref().is_some_and(is_kept) {
            self.input.clear();
        }
        if self.answers.is_empty() && self.input.is_empty() {
            return Ok(());
        }
        let (mut answers, input) = (
            std::mem::take(&mut self.answers),
            std::mem::take(&mut self.input),
        );
        self.state.change(|saved| {
            let collected = &mut saved.collected_approval_responses;
            answers.retain(|answer| {
                let id = answer_id(answer);
                !collected.iter().any(|known| answer_id(known) == id)
            });
            collected.splice(0..0, answers);
            saved.waiting_input.splice(0..0, input);
        })
    }
}

impl Drop for Taken {
    fn drop(&mut self) {
        if self.answers.is_empty() && self.input.is_empty() {
            return;
        }
        if let Err(error) = self.give_back() {
            tracing::warn!(error = %log_text(&error), "the answers of a person are lost; the requests still wait");
        }
    }
}
