//! One turn: the session, the run, and the save.

use std::panic::AssertUnwindSafe;
use std::sync::Arc;

use agent_framework_agent::{SessionKey, SessionStore};
use agent_framework_core::types::{Content, Error, ErrorKind, Message, Result};
use agent_framework_core::{Agent, Delivery, RunRequest, Session, StopToken, Values};
use agent_framework_engine::pending_approvals;
use agent_framework_foundry::toolbox::consent_requests;
use agent_framework_foundry_hosting::{
    ApprovalReply, ErrorSource, InvalidHostedRequest, ParsedAgentRequest, bind_approvals,
    close_approvals, log_failure,
};
use agent_framework_hosting::{Outlet, TurnGuard, Work};
use futures_util::{FutureExt as _, StreamExt as _};
use serde_json::Value;

use crate::failure::Failure;
use crate::frames::{Requests, answered_call, consents};
use crate::host::{Host, check_agent};
use crate::projection::Projection;
use crate::request::{InvocationRequest, Place, asker};

/// What a turn gives to its reader. The end is always the last item.
pub(crate) enum Item {
    Delta(String),
    End(Result<End, Failure>),
}

/// A turn that worked, or that waits for the caller.
#[derive(Default)]
pub(crate) struct End {
    pub(crate) text: String,
    pub(crate) frames: Vec<Value>,
}

/// A turn that did not start yet.
pub(crate) struct Turn {
    pub(crate) host: Arc<Host>,
    pub(crate) request: Arc<InvocationRequest>,
    pub(crate) place: Place,
    pub(crate) input: ParsedAgentRequest,
    pub(crate) delivery: Delivery,
    /// Nobody else can use the session meanwhile.
    pub(crate) guard: TurnGuard,
}

impl Turn {
    /// Starts the turn in a task of its own. When the reader leaves, the run stops in order and the session is still saved.
    pub(crate) fn start(self) -> Work<Item> {
        let stop = StopToken::new();
        Work::start(stop.clone(), move |out| self.work(stop, out))
    }

    async fn work(self, stop: StopToken, out: Outlet<Item>) {
        let host = Arc::clone(&self.host);
        let open = host.common.open.start();
        let Self { guard, .. } = self;
        let running = Running {
            host: &host,
            request: &self.request,
            place: &self.place,
            delivery: self.delivery,
            stop: &stop,
            out: &out,
        };
        let end = running.turn(self.input).await;
        // The caller can send its next turn as soon as it reads the end.
        drop(guard);
        drop(open);
        out.send(Item::End(end)).await;
    }
}

struct Running<'a> {
    host: &'a Host,
    request: &'a Arc<InvocationRequest>,
    place: &'a Place,
    delivery: Delivery,
    stop: &'a StopToken,
    out: &'a Outlet<Item>,
}

type Answer = (String, Requests);

impl Running<'_> {
    async fn turn(&self, input: ParsedAgentRequest) -> Result<End, Failure> {
        let agent = self.or_stopped(self.host.agent.agent(self.request));
        let agent = match agent.await {
            Ok(agent) => agent,
            Err(error) => {
                let failure = || Failure::of_refusal(&error).unwrap_or_else(Failure::preparation);
                return self.pause_or(&error, failure);
            }
        };
        check_agent(agent.as_ref()).map_err(|text| Failure::setup(text, ErrorSource::User))?;
        let store = self.host.store(self.place, self.request);
        let (store, key) = store.map_err(|error| self.failed(&error))?;
        let session = self.load(store.as_ref(), &key).await?;
        let (messages, is_answer) =
            bind(&session, input.messages).map_err(|error| self.failed(&error))?;
        if is_answer {
            // The run can execute a tool for the answer. After a crash the saved session must not take the same answer again.
            let closed = close_approvals(&session).map_err(|error| self.failed(&error))?;
            self.save(store.as_ref(), &key, &closed).await?;
        }
        // Tools find here who asks.
        let context = &self.request.context;
        let run = RunRequest {
            session: Some(session.clone()),
            options: input.options,
            values: Values::new().with(context.clone()).with(asker(context)),
            delivery: self.delivery,
            stop: self.stop.clone(),
            ..RunRequest::new(messages)
        };
        let answer = AssertUnwindSafe(self.run(agent.as_ref(), run)).catch_unwind();
        let answer = answer.await.unwrap_or_else(|_| {
            let text = "The agent stopped in the middle of its work.";
            Err(Error::new(ErrorKind::Agent, text))
        });
        let end = match answer {
            Ok((text, requests)) => {
                let (origins, takes_results) = (
                    &self.host.common.settings.consents,
                    self.host.takes_results(),
                );
                // A session that waits for something that no caller can give must not be saved.
                let frames = requests.into_frames(&session, origins, takes_results);
                let frames = frames.inspect_err(Failure::log)?;
                Ok(End { text, frames })
            }
            Err(error) => self.pause_or(&error, || Failure::of_run(&error)),
        };
        // Also after a failure: the session has the calls that ran.
        self.save(store.as_ref(), &key, &session).await?;
        end
    }

    /// Before the run there is nothing to save, so the work can end where it is.
    async fn or_stopped<T>(&self, work: impl Future<Output = Result<T>>) -> Result<T> {
        let stopped = || Error::new(ErrorKind::Cancelled, "The work was stopped.");
        tokio::select! {
            biased;
            _ = self.stop.stopped() => Err(stopped()),
            _ = self.host.common.open.closing().stopped() => Err(stopped()),
            done = work => done,
        }
    }

    async fn load(&self, store: &dyn SessionStore, key: &SessionKey) -> Result<Session, Failure> {
        match self.or_stopped(store.load(key)).await {
            Ok(Some(session)) => Ok(session),
            Ok(None) => Ok(Session::with_id(&self.place.id)),
            Err(error) => {
                self.log("Failed to load invocation session", &error);
                Err(Failure::of_run(&error))
            }
        }
    }

    async fn save(
        &self,
        store: &dyn SessionStore,
        key: &SessionKey,
        session: &Session,
    ) -> Result<(), Failure> {
        store.save(key, session).await.map_err(|error| {
            // Also when nobody reads the answer any more: the work of the run is lost.
            log_failure(
                &self.host.common.settings.telemetry,
                "Failed to persist invocation session",
                &error,
            );
            Failure::of_run(&error)
        })
    }

    async fn run(&self, agent: &dyn Agent, run: RunRequest) -> Result<Answer> {
        let mut requests = Requests::default();
        let mut stream = agent.respond(run);
        stream.follow(self.host.common.open.closing());
        if self.delivery == Delivery::Whole {
            let answer = stream.finish().await?;
            requests.add_answer(&answer);
            return Ok((answer.text(), requests));
        }
        let (mut text, mut has_text, mut has_all) = (Projection::default(), false, true);
        while let Some(update) = stream.next().await {
            let update = update?;
            requests.add(&update.contents);
            match text.add(&update) {
                Ok(new) if new.is_empty() => {}
                Ok(new) => {
                    has_text = true;
                    has_all &= self.host.common.send(self.out, Item::Delta(new)).await;
                }
                Err(error) => {
                    if let Err(second) = stream.close().await {
                        let what = "Failed to close interrupted Invocations agent stream";
                        self.log(what, &second);
                    }
                    return Err(error);
                }
            }
        }
        // Only here the run says that it ended normally.
        let answer = stream.finish().await?;
        // An agent can also say everything only at its end.
        if requests.is_empty() {
            requests.add_answer(&answer);
        }
        let last = Some(answer.text()).filter(|last| !has_text && !last.is_empty());
        if let Some(last) = last {
            has_all &= self.host.common.send(self.out, Item::Delta(last)).await;
        }
        if !has_all {
            let text = "The server ended before the caller read the whole answer.";
            return Err(Error::new(ErrorKind::Cancelled, text));
        }
        Ok((String::new(), requests))
    }

    /// An error that a person can remove with a consent is a pause.
    fn pause_or(&self, error: &Error, failure: impl FnOnce() -> Failure) -> Result<End, Failure> {
        if let Some(contents) = consent_requests(error) {
            // The agent did not finish, so requests from before the error do not go out.
            let frames = consents(&contents, &self.host.common.settings.consents)
                .inspect_err(Failure::log)?;
            let text = String::new();
            return Ok(End { text, frames });
        }
        self.log(self.what(), error);
        Err(failure())
    }

    fn failed(&self, error: &Error) -> Failure {
        self.log(self.what(), error);
        Failure::of_run(error)
    }

    fn what(&self) -> &'static str {
        match self.delivery {
            Delivery::Whole => "Invocations agent request failed",
            Delivery::Streamed => "Invocations agent stream failed",
        }
    }

    /// A caller that leaves is no failure.
    fn log(&self, what: &str, error: &Error) {
        if !(self.stop.is_stopped() && error.kind() == ErrorKind::Cancelled) {
            log_failure(&self.host.common.settings.telemetry, what, error);
        }
    }
}

/// Checks the answers in the input against the open questions of the session, before the agent sees them. The caller only decides. The
/// call comes from the session. The second value says whether there was an answer.
fn bind(session: &Session, mut messages: Vec<Message>) -> Result<(Vec<Message>, bool)> {
    let contents = || messages.iter().flat_map(|message| &message.contents);
    let results: Vec<String> = contents().filter_map(answered_call).collect();
    if !results.is_empty() {
        let pending = pending_approvals(session)?;
        let calls = pending.values().filter_map(Content::as_approval_request);
        let mut calls = calls.filter_map(|request| request.function_call.as_function_call());
        if calls.any(|call| results.contains(&call.call_id)) {
            let text = "A tool call that waits for approval cannot be answered with a tool result.";
            return Err(InvalidHostedRequest::continuation(text).into());
        }
    }
    let replies = contents().filter_map(Content::as_approval_response);
    let replies: Vec<ApprovalReply> = replies
        .map(|reply| ApprovalReply {
            id: reply.id.clone(),
            approved: Some(reply.approved),
        })
        .collect();
    if replies.is_empty() {
        return Ok((messages, false));
    }
    // A batch can also have the result of a tool that the caller runs. Everything else is new input.
    let is_reply = |content: &Content| {
        content.as_approval_response().is_some() || answered_call(content).is_some()
    };
    if !contents().all(is_reply) {
        let text = "Pending approval replies cannot be mixed with new input.";
        return Err(InvalidHostedRequest::continuation(text).into());
    }
    let mut decisions = bind_approvals(session, &replies)?.into_iter();
    for message in &mut messages {
        for content in &mut message.contents {
            if content.as_approval_response().is_some()
                && let Some(decision) = decisions.next()
            {
                *content = decision;
            }
        }
    }
    Ok((messages, true))
}
