//! Messages that arrive while the run works.
//!
//! They come in at the top of a round, behind the results of the last batch. So each model call goes through the complete chain, and
//! no message stands between a call and its result.

use std::collections::HashSet;
use std::sync::Arc;

use agent_framework_core::transcript::{Origin, Transcript};
use agent_framework_core::types::{ChatResponse, Content, ContentKind, Result};
use agent_framework_core::{RunEvent, Session};
use serde_json::Value;

use crate::contents::open_calls;
use crate::run::Run;

/// What the run knows about late messages.
#[derive(Default)]
pub(crate) struct Late {
    /// It lives as long as the run. The session knows by it who has a message.
    pub(crate) owner: Arc<()>,
    /// The ids of the messages that the run has.
    taken: HashSet<String>,
    /// The conversation of the service before the last request.
    before: ServiceState,
    /// The run goes on after an answer that is in a conversation of the service.
    detour: Option<Detour>,
}

/// Which conversation the service continues.
#[derive(Clone, Default)]
pub(crate) struct ServiceState {
    option: Option<String>,
    session: Option<Value>,
}

/// What the run must know again when the service forgets its conversation in between.
struct Detour {
    service: ServiceState,
    /// The conversation until the last answer. The run itself keeps only what the service does not have.
    conversation: Transcript,
}

impl Run {
    /// Moves the waiting messages into the run, first the ones that an earlier run left. The source hears of it before the model call
    /// that has them. A message that comes a second time is not taken again.
    pub(crate) async fn take_late_messages(&mut self) -> Result<()> {
        let mut messages = self.adopt_left()?;
        messages.retain(|(id, _)| self.late.taken.insert(id.clone()));
        if let Some(source) = self.setup.late_messages.clone() {
            let mut new = source.receive().await?;
            // An earlier run can have taken a message and ended before the source heard of it.
            let given: Vec<String> = new.iter().map(|(id, _)| id.clone()).collect();
            new.retain(|(id, _)| self.late.taken.insert(id.clone()));
            // From here on, a drop or an error loses no message.
            self.keep_taken(&new)?;
            if !given.is_empty() {
                source.acknowledge(&given).await?;
            }
            messages.extend(new);
        }
        if messages.is_empty() {
            return Ok(());
        }
        let mut ids = Vec::with_capacity(messages.len());
        let mut is_recorded = true;
        for (id, message) in messages {
            ids.push(id);
            is_recorded &= self.record_late(&message)?;
            let message = Arc::new(message);
            let key = self.conversation.push(Arc::clone(&message), Origin::Late);
            self.made_places.insert(key, self.made.len());
            self.made.push(message);
        }
        if is_recorded {
            self.forget_taken()?;
        }
        self.setup.observe(RunEvent::messages_taken(ids)).await
    }

    /// Ends the source, because the run has its answer. `true`: a message came in between, and the run must go on.
    ///
    /// The source decides in one step. So a message is either in this run, or the program knows that it still waits. After a limit
    /// the run cannot go on, and a waiting message stays with the source.
    pub(crate) async fn close_late_messages(&mut self, is_limited: bool) -> Result<bool> {
        let Some(source) = self.setup.late_messages.clone() else {
            return Ok(false);
        };
        let is_closed = source.close().await?;
        Ok(!is_closed && !is_limited)
    }

    /// Takes over an answer without calls, because late messages wait. A service that keeps the conversation has this answer, so it
    /// gets only the messages.
    pub(crate) fn go_on_for_late(&mut self, response: ChatResponse) {
        if response.conversation_id.is_none() {
            self.accept(response);
            return;
        }
        let mut detour = self.late.detour.take().unwrap_or_else(|| Detour {
            service: self.late.before.clone(),
            conversation: Transcript::new(),
        });
        detour.conversation.extend(self.conversation.for_call());
        for message in &response.messages {
            detour.conversation.push(message.clone(), Origin::Run);
        }
        self.late.detour = Some(detour);
        self.accept(response);
        let is_answer = |contents: &[Content]| !contents.iter().any(is_result);
        let entries = self.conversation.entries_mut();
        entries.pop_if(|entry| is_answer(&entry.message.contents));
    }

    /// Looks at the conversation of a new answer. The answer to a late message can be without a conversation. Then the service does
    /// not keep it any more, and the run goes back to the state before the detour with all messages.
    pub(crate) fn follow_late(&mut self, before: ServiceState, response: &ChatResponse) {
        self.late.before = before;
        if response.conversation_id.is_some() {
            if !open_calls(&response.messages).is_empty() {
                self.late.detour = None;
            }
            return;
        }
        let Some(mut detour) = self.late.detour.take() else {
            return;
        };
        self.go_back(detour.service);
        detour.conversation.extend(self.conversation.for_call());
        // Its middleware knows the messages by their keys. So the conversation goes on with its own keys, and none comes a second time.
        self.conversation.clear();
        self.conversation.extend(detour.conversation.for_call());
        self.made_places.clear();
    }

    /// Which conversation the service continues now.
    pub(crate) fn service_state(&self) -> ServiceState {
        ServiceState {
            option: self.options.conversation_id.clone(),
            session: self.setup.session().and_then(Session::service_id),
        }
    }

    /// Goes back to an earlier conversation of the service.
    pub(crate) fn go_back(&mut self, before: ServiceState) {
        self.options.conversation_id = before.option;
        if let Some(session) = self.setup.session() {
            session.set_service_id(before.session);
        }
    }
}

fn is_result(content: &Content) -> bool {
    matches!(
        content.kind,
        ContentKind::FunctionResult(_)
            | ContentKind::ShellResult(_)
            | ContentKind::ComputerResult(_)
    )
}
