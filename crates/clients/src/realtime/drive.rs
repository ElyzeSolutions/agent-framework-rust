//! Reads a session and runs its tools at the same time.

use std::future;
use std::sync::Arc;
use std::task::{Context, Poll};

use agent_framework_core::types::{Content, FunctionCall, Result, Role};
use agent_framework_core::{Emitter, ToolChoice, ToolRunner};
use agent_framework_media::realtime::{
    AnsweredItem, ClientMessage, RealtimeItem, RealtimeResponseOptions, RealtimeStream, ServerBody,
    ServerMessage, ServerMessageKind,
};
use futures_util::StreamExt as _;

use super::call::{self, End};
use super::calls::{Calls, Ended, Waiting};
use super::needs_input;
use super::session::Shared;

/// What happens next.
enum Event {
    Said(Option<Result<ServerMessage>>),
    Ended(Ended),
}

/// One reader of a session.
pub(super) struct Drive {
    shared: Arc<Shared>,
    messages: RealtimeStream,
    calls: Calls,
    /// The model has a result that it did not answer.
    owes_answer: bool,
    /// The service can say more.
    is_open: bool,
    /// The program must do something, so the stream ends when the tools are done.
    leaves: bool,
}

impl Drive {
    pub(super) fn new(shared: Arc<Shared>) -> Self {
        Self {
            messages: shared.session.receive(),
            calls: Calls::new(shared.rules.is_parallel),
            owes_answer: false,
            is_open: true,
            leaves: false,
            shared,
        }
    }

    pub(super) async fn run(mut self, mut out: Emitter<ServerMessage>) -> Result<()> {
        loop {
            self.calls.start(&self.shared);
            let listens = self.is_open && !self.leaves;
            if self.calls.is_empty() {
                self.ask_for_answer().await?;
                if !listens {
                    return Ok(());
                }
            }
            match future::poll_fn(|context| self.poll(context, listens)).await {
                Event::Said(None) => self.is_open = false,
                Event::Said(Some(message)) => {
                    let message = message?;
                    let calls = self.notice(&message);
                    // The reader knows of a call before its tool runs.
                    out.send(message).await;
                    for call in calls {
                        self.take(call).await?;
                    }
                }
                Event::Ended(ended) => self.end(ended, &mut out).await?,
            }
        }
    }

    /// The end of a tool comes first, so that a service that says much does not hold it back.
    fn poll(&mut self, context: &mut Context<'_>, listens: bool) -> Poll<Event> {
        if let Poll::Ready(Some(ended)) = self.calls.poll_ended(context) {
            return Poll::Ready(Event::Ended(ended));
        }
        if listens {
            return self.messages.poll_next_unpin(context).map(Event::Said);
        }
        Poll::Pending
    }

    /// Reads what the message changes, and gives its calls.
    fn notice(&mut self, message: &ServerMessage) -> Vec<FunctionCall> {
        self.shared.follow(message);
        let kind = &message.kind;
        if *kind == ServerMessageKind::RESPONSE_CREATED {
            // This answer already knows the results.
            self.owes_answer = false;
        }
        let item = match &message.body {
            ServerBody::Item(item) => Some(item),
            _ => None,
        };
        let is_person = |item: &AnsweredItem| {
            let role = item.item.as_ref().and_then(|item| item.role.as_ref());
            *kind == ServerMessageKind::ITEM_ADDED && role == Some(&Role::USER)
        };
        if *kind == ServerMessageKind::INPUT_SPEECH_STARTED || item.is_some_and(is_person) {
            self.shared.limits().begin_turn();
        }
        if *kind != ServerMessageKind::RESPONSE_ITEM_DONE {
            return Vec::new();
        }
        let contents = item.and_then(|item| item.item.as_ref());
        let contents = contents.map_or(&[][..], |item| &item.contents);
        let calls = contents.iter().filter_map(Content::as_function_call);
        let calls: Vec<_> = calls.cloned().collect();
        if !calls.is_empty() {
            let answer = item.and_then(|item| item.response_id.as_ref());
            self.shared.limits().begin_round(answer);
        }
        calls
    }

    /// Decides what happens with a call.
    async fn take(&mut self, call: FunctionCall) -> Result<()> {
        let rules = &self.shared.rules;
        let tool = self.shared.tool(&call.name);
        let is_ours = tool.as_ref().is_some_and(|tool| {
            matches!(tool.runner(), ToolRunner::Local(_)) && !tool.spec().needs_approval
        });
        if !is_ours && (tool.is_some() || rules.ends_on_unknown_calls) {
            self.leaves = true;
            return Ok(());
        }
        let Some(round) = self.shared.limits().place() else {
            return self.give(call::no_place(&call)).await;
        };
        let Some(tool) = tool else {
            self.shared.limits().end(round, true);
            return self.give(call::unknown(&call)).await;
        };
        self.calls.push(Waiting { call, tool, round });
        Ok(())
    }

    async fn end(&mut self, ended: Ended, out: &mut Emitter<ServerMessage>) -> Result<()> {
        let Ended {
            end,
            round,
            wants_answer,
        } = ended;
        if wants_answer {
            self.shared.limits().reach(round);
        }
        match end {
            End::Result(result) => {
                self.shared.limits().end(round, false);
                self.give(result).await
            }
            End::Failed(result) => {
                self.shared.limits().end(round, true);
                self.give(result).await
            }
            End::Question(contents) => {
                self.leaves = true;
                let item = AnsweredItem {
                    item: Some(RealtimeItem::new(contents)),
                    ..AnsweredItem::default()
                };
                let message = ServerMessage::new(needs_input(), ServerBody::Item(item));
                out.send(message).await;
                Ok(())
            }
            End::Over(result) => {
                self.leaves = true;
                match result {
                    Some(result) => self.give(result).await,
                    None => Ok(()),
                }
            }
            End::Abort(error) => Err(error),
        }
    }

    /// Sends a result to the model.
    async fn give(&mut self, result: Content) -> Result<()> {
        let item = RealtimeItem::new(vec![result]);
        self.send(ClientMessage::add_item(item)).await?;
        self.owes_answer = true;
        Ok(())
    }

    /// Lets the model answer the results, as soon as it is free. When the program has the word, it does that itself.
    async fn ask_for_answer(&mut self) -> Result<()> {
        if !self.owes_answer || self.leaves || self.shared.is_answering() {
            return Ok(());
        }
        self.owes_answer = false;
        let tool_choice = self
            .shared
            .limits()
            .is_reached()
            .then_some(ToolChoice::NONE);
        let options = RealtimeResponseOptions {
            tool_choice,
            ..RealtimeResponseOptions::default()
        };
        self.send(ClientMessage::respond(options)).await
    }

    async fn send(&mut self, message: ClientMessage) -> Result<()> {
        let sent = self.shared.session.send(message).await;
        if self.is_open {
            return sent;
        }
        // The person hung up while the tool worked. Nobody waits for the result.
        if sent.is_err() {
            tracing::debug!("The live session ended before the result of a tool.");
        }
        Ok(())
    }
}
