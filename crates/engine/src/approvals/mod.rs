//! The places of the approvals in a run. This part does not exist yet: a run without it asks for approvals, and no answer to such a
//! request runs a tool.
//!
//! 1. [`Run::resolve_input`] comes before the first model call. It reads the answers of a person and the results of the caller, checks
//!    them against the requests in the session, runs the approved calls with [`Run::execute`](crate::run::Run::execute), and puts the
//!    results into the conversation.
//! 2. [`classify`](crate::batch::classify::classify) sorts the calls of an answer. With a session of the caller, the calls that could
//!    run wait beside the others, and the caller does not see them.
//! 3. [`Run::store_requests`] comes with each answer that the caller gets and that waits for somebody. The session has the requests
//!    before the caller sees them.
//! 4. [`Run::drop_answered_requests`] takes answered requests out of the input of the model.

use agent_framework_core::types::{ChatResponse, Content, Result};
use agent_framework_core::{Session, keys};
use serde_json::Value;

use crate::RunEnd;
use crate::contents::all;
use crate::drive::Out;
use crate::run::Run;
use crate::{RunSession, budget::Budget};

/// What the run does after its input is resolved.
pub(crate) enum Start {
    /// Asks the model.
    Go,
    /// Ends without a model call: something still waits, or a tool ended the run.
    #[expect(dead_code, reason = "the approvals part makes it")]
    End(RunEnd),
}

impl Run {
    /// The session that holds approvals. Only a session of the caller can: the caller must bring it back with the answer.
    pub(crate) fn approval_session(&self) -> Option<&Session> {
        match &self.setup.session {
            RunSession::Caller(session) => Some(session),
            _ => None,
        }
    }

    /// Before the first model call: answers of a person and results of the caller.
    #[expect(
        clippy::unused_async,
        clippy::unused_async_trait_impl,
        reason = "the approvals part runs approved calls here"
    )]
    pub(crate) async fn resolve_input(&mut self, _out: &Out) -> Result<Start> {
        let mut messages = self
            .conversation
            .entries()
            .iter()
            .map(|entry| &entry.message);
        let has_answer = all(&mut messages).any(|content| content.as_approval_response().is_some());
        if has_answer {
            tracing::debug!("the input has answers to approval requests");
        }
        Ok(Start::Go)
    }

    /// Before the caller gets an answer that waits for somebody.
    #[expect(
        clippy::unnecessary_wraps,
        reason = "the approvals part can refuse a request here"
    )]
    pub(crate) fn store_requests(&mut self, response: &ChatResponse) -> Result<()> {
        let contents = response
            .messages
            .iter()
            .flat_map(|message| &message.contents);
        let count = contents.filter(|content| Content::as_approval_request(content).is_some());
        if self.approval_session().is_some() && count.count() > 0 {
            self.has_pending_requests = true;
        }
        Ok(())
    }

    /// Before the first model call: requests that have an answer are nothing for the model.
    #[expect(
        clippy::unused_self,
        reason = "the approvals part changes the conversation here"
    )]
    pub(crate) fn drop_answered_requests(&mut self) {}

    /// At the end of a run. The counters stay in the session only while a request waits, and only when somebody keeps them there.
    pub(crate) fn end_budget(&mut self) {
        let Some(session) = self.approval_session() else {
            return;
        };
        if !session.contains(keys::BUDGET) {
            return;
        }
        if self.has_pending_requests {
            let saved = self.budget.to_saved(&*self.setup.config.clock);
            session.set(keys::BUDGET, Value::Object(saved));
        } else {
            session.remove(keys::BUDGET);
        }
    }

    /// The answer of the provider does not count, so its run did not happen.
    pub(crate) fn forget_budget(&mut self) {
        self.budget = Budget::new(&*self.setup.config.clock);
        if let Some(session) = self.approval_session() {
            session.remove(keys::BUDGET);
        }
    }
}
