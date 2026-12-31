//! Writes the updates of the agent into the answer. A question goes out only after the session knows it.

use std::collections::BTreeSet;

use agent_framework_core::Session;
use agent_framework_core::types::{AgentResponseUpdate, Content, ContentKind, ErrorKind};
use agent_framework_foundry_hosting::issue_approvals_as;

use super::session::{CLAIM, Sessions, marked};
use crate::convert::{answered_call, call_id, encode_approval_id};
use crate::failure::{Failure, Result};
use crate::output::{Meaning, Output};
use crate::server::{Exchange, Sink};

/// Updates behind a question wait until the run ends, because only then the session has all questions.
const MOST_WAITING: usize = 4096;
const LARGEST_WAITING: usize = 4 * 1024 * 1024;

pub(super) const NEEDS_STORE: &str = "Approval and user-input continuation requires store=true.";
pub(super) const CONSENT_NEEDS_STORE: &str = "OAuth consent continuation requires store=true.";

pub(super) fn is_question(content: &Content) -> bool {
    matches!(content.kind, ContentKind::ApprovalRequest(_))
}

fn is_consent(content: &Content) -> bool {
    matches!(content.kind, ContentKind::ConsentRequest(_))
}

/// Updates that wait for the end of the run.
#[derive(Debug, Default)]
pub(super) struct Waiting {
    updates: Vec<AgentResponseUpdate>,
    size: usize,
}

impl Waiting {
    /// True when the update must wait, because it has a question or stands behind one.
    pub(super) fn takes(&self, update: &AgentResponseUpdate) -> bool {
        !self.updates.is_empty() || update.contents.iter().any(is_question)
    }

    pub(super) fn add(&mut self, update: AgentResponseUpdate) -> Result<()> {
        if self.updates.len() >= MOST_WAITING {
            return Err(Failure::public(
                "Deferred approval output exceeds the update-count limit.",
            ));
        }
        let size = serde_json::to_vec(&update).map_or(LARGEST_WAITING, |json| json.len());
        self.size = self.size.saturating_add(size);
        if self.size > LARGEST_WAITING {
            return Err(Failure::public(
                "Deferred approval output exceeds the serialized-size limit.",
            ));
        }
        self.updates.push(update);
        Ok(())
    }

    pub(super) fn into_updates(self) -> Vec<AgentResponseUpdate> {
        self.updates
    }
}

/// The way from the agent to the caller.
pub(super) struct Publisher<'a> {
    pub(super) exchange: &'a Exchange,
    pub(super) output: &'a mut Output,
    pub(super) sink: &'a Sink,
    /// `None`: nothing of this turn is kept.
    pub(super) sessions: Option<&'a Sessions>,
    pub(super) session: &'a Session,
    pub(super) has_parser: bool,
    pub(super) host_history: bool,
    /// The conversation has the end of this answer already.
    pub(super) is_committed: bool,
    /// Calls that the caller has to run.
    pub(super) calls: BTreeSet<String>,
}

impl Publisher<'_> {
    /// An answer that is not kept cannot ask for something, because nobody could go on with it.
    pub(super) fn check(&self, update: &AgentResponseUpdate) -> Result<()> {
        if self.exchange.mode.stored {
            return Ok(());
        }
        if update.contents.iter().any(is_consent) {
            return Err(Failure::prompt(CONSENT_NEEDS_STORE));
        }
        let mut contents = update.contents.iter();
        if contents.any(|it| is_question(it) || it.user_input_request) {
            return Err(Failure::prompt(NEEDS_STORE));
        }
        Ok(())
    }

    /// Writes updates. `is_whole` says that each one is a whole message.
    pub(super) async fn publish(
        &mut self,
        mut updates: Vec<AgentResponseUpdate>,
        is_whole: bool,
        is_counted: bool,
    ) -> Result<()> {
        if !self.has_parser {
            self.track(&updates);
        }
        if updates.iter().flat_map(|it| &it.contents).any(is_question) {
            self.issue(&mut updates).await?;
        }
        let meaning = Meaning {
            is_whole,
            is_counted,
            session_id: Some(self.session.id()),
            ..Meaning::default()
        };
        for update in &updates {
            self.output.update(update, meaning)?;
            self.flush().await;
        }
        Ok(())
    }

    pub(super) async fn flush(&mut self) {
        let closing = &self.exchange.closing;
        self.sink.flush(&mut self.output.answer, closing).await;
    }

    /// Without a parser, nobody can give the result of a call that the caller has to run.
    fn track(&mut self, updates: &[AgentResponseUpdate]) {
        for content in updates.iter().flat_map(|it| &it.contents) {
            if let Some(id) = answered_call(content) {
                self.calls.remove(&id);
                continue;
            }
            let is_other = matches!(content.kind, ContentKind::ApprovalResponse(_));
            if content.user_input_request
                && !is_other
                && !is_question(content)
                && !is_consent(content)
            {
                self.calls.extend(call_id(content));
            }
        }
    }

    /// Gives the questions new ids and saves the session, before the caller reads them.
    async fn issue(&mut self, updates: &mut [AgentResponseUpdate]) -> Result<()> {
        let sessions = self
            .sessions
            .filter(|_| self.exchange.mode.stored)
            .ok_or_else(|| Failure::prompt(NEEDS_STORE))?;
        let questions = updates.iter().flat_map(|it| &it.contents);
        let questions: Vec<Content> = questions.filter(|it| is_question(it)).cloned().collect();
        let answer = &self.output.answer;
        let issued = issue_approvals_as(self.session, &questions, || answer.new_id("mcpr"));
        let issued = issued.map_err(|error| match error.kind() {
            // These texts are fixed. An error of a damaged session can have a part of it.
            ErrorKind::AgentInvalidResponse => Failure::public(error.message().to_owned()),
            _ => Failure::internal(error),
        })?;
        self.save(sessions).await?;
        let mut issued = issued.into_iter();
        let contents = updates.iter_mut().flat_map(|it| &mut it.contents);
        for content in contents.filter(|it| is_question(it)) {
            let (Some(request), Some(issued)) = (content.as_approval_request_mut(), issued.next())
            else {
                continue;
            };
            let id = encode_approval_id(&issued.request_id, &issued.occurrence);
            request.id.clone_from(&id);
            self.output.add_question_ids([(id, issued.id)]);
        }
        Ok(())
    }

    async fn save(&self, sessions: &Sessions) -> Result<()> {
        let id = &self.exchange.id;
        sessions.save(id, self.session).await?;
        if let Some(conversation) = &self.exchange.conversation
            && !self.is_committed
        {
            let mark = (!self.host_history).then_some((CLAIM, &**id));
            let copy = marked(self.session, false, mark)?;
            sessions.save(conversation, &copy).await?;
        }
        Ok(())
    }
}
