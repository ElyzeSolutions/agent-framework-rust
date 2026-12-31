//! The work on one answer: the answers of the person, the prompt, and then the events until the end.

use std::sync::Arc;

use agent_framework_core::types::{AgentResponseUpdate, Error, ErrorKind, Result};
use agent_framework_core::{Emitter, Session};
use copilot_sdk::rpc::PermissionDecisionRequest;
use copilot_sdk::{EventSubscription, MessageOptions, SessionEvent};
use futures_util::FutureExt;
use tokio::sync::mpsc;
use tokio::time::sleep_until;

use crate::answer::Answer;
use crate::approvals::{Decision, forget, keep, request};
use crate::desk::{Desk, Signal, answer};
use crate::events::{News, is_inner, read, text};
use crate::open::Open;
use crate::watch::Watch;

/// What Copilot reads about a call that a person refused.
const REFUSED: &str = "Error: Tool call invocation was rejected by user.";
/// What Copilot reads about a call that nobody decided.
const PASSED: &str = "The person did not allow this call and sent a new message.";

/// The conversation, and what comes from it.
pub(crate) struct Line {
    pub(crate) open: Open,
    pub(crate) session: Arc<copilot_sdk::session::Session>,
    /// The id of the conversation.
    pub(crate) id: String,
    pub(crate) desk: Arc<Desk>,
    pub(crate) events: EventSubscription,
    pub(crate) signals: mpsc::UnboundedReceiver<Signal>,
}

pub(crate) struct Work<'a> {
    pub(crate) session: &'a Session,
    /// The reader of a stream.
    pub(crate) out: Option<&'a Emitter<AgentResponseUpdate>>,
    pub(crate) answer: Answer<'a>,
    pub(crate) watch: Watch,
}

/// The message that this run sent. The conversation can still say something about the one before it.
struct Place {
    /// `None`: there is none, or an old program that gives it no id. Then every event counts.
    message: Option<String>,
    /// Copilot works for this run.
    has_started: bool,
    /// Copilot works on the message, so its end is the end of the run.
    can_end: bool,
}

impl Place {
    /// Whether the event is for this run.
    fn is_ours(&mut self, event: &SessionEvent) -> bool {
        let Some(message) = self.message.as_deref().filter(|_| !self.can_end) else {
            return true;
        };
        let name = match event.event_type.as_str() {
            "user.message" => "messageId",
            "assistant.message" | "session.error" => "originatingMessageId",
            _ => "",
        };
        if !is_inner(event) && text(&event.data, name) == Some(message) {
            self.has_started = true;
            self.can_end = true;
            return true;
        }
        self.has_started
            && !matches!(
                event.event_type.as_str(),
                "session.idle" | "session.autopilot_stopped"
            )
    }
}

fn failed(error: copilot_sdk::Error) -> Error {
    let text = format!("GitHub Copilot request failed: {error}");
    Error::new(ErrorKind::Agent, text).with_source(error)
}

impl Work<'_> {
    pub(crate) async fn all(
        &mut self,
        line: &mut Line,
        decisions: Vec<Decision>,
        message: Option<MessageOptions>,
    ) -> Result<()> {
        let goes_on = !decisions.is_empty();
        if goes_on {
            // What came until now is about the time before the answers.
            while matches!(line.events.recv().now_or_never(), Some(Ok(_))) {}
        }
        for decision in decisions {
            self.decide(line, decision).await?;
        }
        let mut place = Place {
            message: None,
            has_started: true,
            can_end: true,
        };
        if let Some(message) = message {
            let id = line.session.send(message).await.map_err(failed)?;
            place.message = Some(id).filter(|id| !id.is_empty());
            place.can_end = place.message.is_none();
            place.has_started = goes_on || place.can_end;
        }
        self.read(line, &mut place).await
    }

    /// Tells Copilot what the person said.
    async fn decide(&mut self, line: &Line, decision: Decision) -> Result<()> {
        let Decision {
            id,
            question,
            call,
            approved,
        } = decision;
        // Before anything runs, so that no second run can use the same answer.
        forget(self.session, &id)?;
        let is_yes = approved == Some(true);
        let name = call.name.clone();
        if is_yes {
            if !call.call_id.is_empty() {
                self.watch.allow(&call.call_id);
            }
            line.desk.allow(call);
        }
        let refusal = if approved.is_none() { PASSED } else { REFUSED };
        let request = PermissionDecisionRequest {
            decision_context: None,
            request_id: question.into(),
            result: answer(is_yes, refusal),
        };
        let permissions = line.session.rpc();
        let permissions = permissions.permissions();
        let result = permissions
            .handle_pending_permission_request(request)
            .await
            .map_err(failed)?;
        if is_yes && !result.success {
            let text = format!(
                "GitHub Copilot does not wait for the approval of '{name}' any more, so the call did not run."
            );
            return Err(Error::new(ErrorKind::Agent, text));
        }
        Ok(())
    }

    /// Reads until Copilot is done, or until only a person can go on.
    async fn read(&mut self, line: &mut Line, place: &mut Place) -> Result<()> {
        let closed = line.session.client().connection_closed();
        loop {
            let end = self.watch.end(line.desk.has_running_tools());
            let quiet = async {
                match end {
                    Some(end) => sleep_until(end).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                biased;
                Some(signal) = line.signals.recv() => match signal {
                    Signal::Question(id, call) => {
                        // Another tool of Copilot can have the name of one of ours.
                        let own = (!call.hosted).then_some(call.name.as_str());
                        let forced = own.map_or_default(|name| line.desk.forced(name));
                        let question = request(&id, *call, &line.id);
                        self.watch.ask(question.with_forced_arguments(forced));
                    }
                    Signal::ToolDone => self.watch.tool_ended(),
                    Signal::Abort(error) => return Err(error),
                },
                event = line.events.recv() => {
                    let Ok(event) = event else {
                        return Err(lost());
                    };
                    if self.take(&event, place).await? {
                        return self.done(&line.id);
                    }
                }
                () = closed.cancelled() => return Err(lost()),
                () = quiet => return self.wait(&line.id).await,
            }
        }
    }

    /// `true`: Copilot is done.
    async fn take(&mut self, event: &SessionEvent, place: &mut Place) -> Result<bool> {
        self.watch.see(event);
        if !place.is_ours(event) {
            return Ok(false);
        }
        let part = match read(event, place.message.as_deref())? {
            News::Nothing => None,
            News::Part(part) => Some(self.answer.part(*part, event)?),
            News::Message(message) => self.answer.message(*message)?,
            News::End => return Ok(true),
        };
        self.send(part).await;
        Ok(false)
    }

    async fn send(&self, part: Option<AgentResponseUpdate>) {
        if let Some((out, part)) = self.out.zip(part) {
            out.send(part).await;
        }
    }

    fn done(&mut self, conversation: &str) -> Result<()> {
        // Copilot does not wait for its questions any more.
        keep(self.session, conversation, &[])?;
        self.answer.end(Vec::new())?;
        Ok(())
    }

    /// Ends the run with the questions for the person. The conversation goes on with the next run.
    async fn wait(&mut self, conversation: &str) -> Result<()> {
        let questions = std::mem::take(&mut self.watch.questions);
        keep(self.session, conversation, &questions)?;
        let part = self.answer.end(questions)?;
        self.send(part).await;
        Ok(())
    }
}

fn lost() -> Error {
    let text = "GitHub Copilot ended before the answer was complete.";
    Error::new(ErrorKind::Agent, text)
}
