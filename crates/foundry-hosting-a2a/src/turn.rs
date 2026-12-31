//! One turn of an agent: the session, the run, and the save.

use std::panic::AssertUnwindSafe;
use std::sync::Arc;

use agent_framework_a2a::a2a_to_run;
use agent_framework_a2a::protocol::{A2AError, Part, TaskState};
use agent_framework_agent::{SessionKey, SessionStore};
use agent_framework_core::types::{Error, ErrorKind, Message, Result, Role};
use agent_framework_core::{Agent, Delivery, RunRequest, Session, Values};
use agent_framework_foundry::toolbox::consent_requests;
use agent_framework_foundry_hosting::{InvalidHostedRequest, close_approvals, log_failure};
use futures_util::{FutureExt as _, StreamExt as _};

use crate::FAILED;
use crate::asks::{APPROVAL_TASK, Asks, Outcome, consent_outcome};
use crate::caller::Caller;
use crate::emit::Events;
use crate::replies::{Decisions, bind};
use crate::request::{HostedA2ARequest, asker};
use crate::shared::{AgentJob, Shared};
use crate::snapshots::Snapshots;

pub(crate) const BUSY: &str =
    "Another request is currently operating on this context. Retry in a few seconds.";
const UNFINISHED: &str = "A2A hosting cannot resume an unfinished provider operation.";

/// Why a turn did not come to its normal end.
pub(crate) enum Stop {
    /// The task goes on waiting. The caller reads the text.
    Waiting(String),
    /// The message is wrong for this task.
    Refused(A2AError),
    /// The task fails. The caller reads the text.
    Failed(String),
}

impl Stop {
    fn failed() -> Self {
        Self::Failed(FAILED.to_owned())
    }
}

/// The new messages for the agent.
enum Input {
    New(Vec<Message>),
    /// The decisions for the open questions. The session knows the questions.
    Decisions,
}

pub(crate) struct Turn<'a> {
    shared: &'a Shared,
    job: &'a AgentJob,
    caller: Caller,
    request: Arc<HostedA2ARequest>,
    events: &'a Events,
}

impl<'a> Turn<'a> {
    pub(crate) fn new(
        shared: &'a Shared,
        job: &'a AgentJob,
        caller: Caller,
        request: HostedA2ARequest,
        events: &'a Events,
    ) -> Self {
        let request = Arc::new(request);
        Self {
            shared,
            job,
            caller,
            request,
            events,
        }
    }

    /// Does the work from the first event to the last.
    pub(crate) async fn work(self) {
        let conversation = self.caller.conversation(&self.request.context_id);
        let end = match self.input() {
            Err(stop) => Err(stop),
            Ok(input) => match self.job.turns.start_now(&conversation) {
                None => Err(self.refused_or_waiting(BUSY.to_owned(), A2AError::invalid_request)),
                Some(guard) => {
                    let end = self.turn(&conversation, input).await;
                    // The conversation is free again before the caller learns the end.
                    drop(guard);
                    end
                }
            },
        };
        let events = self.events;
        if events.run.is_canceled() {
            return events.status(TaskState::Canceled, Vec::new()).await;
        }
        match (end, &self.request.task) {
            (Ok((state, parts)), _) => events.status(state, parts).await,
            (Err(Stop::Waiting(text)), Some(task)) => events.ask_again(task, text).await,
            (Err(Stop::Refused(error)), _) => events.send(Err(error)).await,
            (Err(Stop::Failed(text) | Stop::Waiting(text)), _) => {
                events
                    .status(TaskState::Failed, vec![Part::text(text)])
                    .await;
            }
        }
    }

    /// A task that waits can get a better message. A new task has nothing to wait for.
    fn refused_or_waiting(&self, text: String, refuse: impl FnOnce(String) -> A2AError) -> Stop {
        match self.request.task {
            Some(_) => Stop::Waiting(text),
            None => Stop::Refused(refuse(text)),
        }
    }

    fn input(&self) -> Result<Input, Stop> {
        let task = self.request.task.as_ref();
        if task.is_some_and(|task| task.status.state == TaskState::InputRequired) {
            return Ok(Input::Decisions);
        }
        let run = a2a_to_run(&self.request.message, Some(&self.shared.input_modes));
        match run {
            Ok(run) => Ok(Input::New(run.input)),
            Err(error) => {
                let text = error.message().to_owned();
                Err(self.refused_or_waiting(text, A2AError::invalid_params))
            }
        }
    }

    async fn turn(&self, conversation: &str, input: Input) -> Result<Outcome, Stop> {
        let run = &self.events.run;
        let agent = self.job.agent.agent(&self.request);
        let agent = self.shared.or_stopped(run, agent).await;
        let agent = match agent {
            Ok(agent) => agent,
            Err(error) => {
                // The function of the program wrote this text for the caller.
                if let Some(refusal) = InvalidHostedRequest::find(&error) {
                    let text = refusal.message().to_owned();
                    return Err(match self.request.task {
                        Some(_) => Stop::Waiting(text),
                        None => Stop::Failed(text),
                    });
                }
                return self.consent_or_failed(&error);
            }
        };
        let config = self.shared.config.now();
        let store = self.job.store(&config, &self.caller, conversation);
        let (store, key) = store.map_err(|error| self.failed(&error))?;
        let session = self.shared.or_stopped(run, store.load(&key)).await;
        let session = session.map_err(|error| self.failed(&error))?;
        let session = session.unwrap_or_else(|| Session::with_id(conversation));
        let (messages, is_answer) = self.bind(&session, input)?;
        self.events.status(TaskState::Working, Vec::new()).await;
        // The store takes this state only from one container. So only one of them goes on with a task that waited.
        self.events.saved().await;
        if run.stop.is_stopped() {
            return Err(Stop::failed());
        }
        if is_answer {
            // The run can execute a tool for the answer. After a crash the saved session must not take the same answer again.
            let closed = close_approvals(&session).map_err(|error| self.failed(&error))?;
            self.save(store.as_ref(), &key, &closed).await?;
        } else {
            // New input ends the questions of an earlier task, also when this turn asks nothing.
            session.remove(APPROVAL_TASK);
        }
        self.run_and_save(agent.as_ref(), messages, &session, (store.as_ref(), &key))
            .await
    }

    fn bind(&self, session: &Session, input: Input) -> Result<(Vec<Message>, bool), Stop> {
        let messages = match input {
            Input::New(messages) => return Ok((messages, false)),
            Input::Decisions => bind(session, &self.request.task_id, &self.request.message),
        };
        match messages.map_err(|error| self.failed(&error))? {
            Decisions::Complete(decisions) => Ok((vec![Message::new(Role::USER, decisions)], true)),
            Decisions::Refused(text) => Err(Stop::Waiting(text)),
            Decisions::Superseded(text) => Err(Stop::Refused(A2AError::invalid_request(text))),
        }
    }

    async fn run_and_save(
        &self,
        agent: &dyn Agent,
        messages: Vec<Message>,
        session: &Session,
        (store, key): (&dyn SessionStore, &SessionKey),
    ) -> Result<Outcome, Stop> {
        let mut snapshots = Snapshots::new(&self.shared.output_modes);
        let run = self.run(agent, messages, session, &mut snapshots);
        // The session goes on after a panic: it has what the run wrote before.
        let run = AssertUnwindSafe(run).catch_unwind().await;
        let run = run.unwrap_or_else(|_| {
            let text = "The agent stopped in the middle of its work.";
            Err(Error::new(ErrorKind::Agent, text))
        });
        if self.events.run.is_canceled() {
            // Nobody gets an answer any more. The session still has the calls that ran.
            self.save(store, key, session).await?;
            return Err(Stop::failed());
        }
        let (outcome, has_answer) = match run {
            Ok((asks, is_unfinished)) => {
                let origins = &self.job.consents;
                // A session that waits for something that no caller can give must not be saved.
                let outcome = asks.outcome(session, &self.request.task_id, origins);
                let outcome = outcome.map_err(|error| self.wrong_output(&error))?;
                if is_unfinished && outcome.0 == TaskState::Completed {
                    ((TaskState::Failed, vec![Part::text(UNFINISHED)]), false)
                } else {
                    (outcome, true)
                }
            }
            Err(error) => match self.consent_or_failed(&error) {
                Ok(outcome) => (outcome, true),
                Err(stop) => {
                    // The session has the calls that ran.
                    self.save(store, key, session).await?;
                    return Err(stop);
                }
            },
        };
        if has_answer {
            match snapshots.flush(true) {
                Ok(last) => self.events.artifact(last).await,
                Err(error) => {
                    let stop = self.failed(&error);
                    self.save(store, key, session).await?;
                    return Err(stop);
                }
            }
        }
        self.save(store, key, session).await?;
        Ok(outcome)
    }

    /// Gives what the agent asked, and whether the work goes on at the provider.
    async fn run(
        &self,
        agent: &dyn Agent,
        messages: Vec<Message>,
        session: &Session,
        snapshots: &mut Snapshots,
    ) -> Result<(Asks, bool)> {
        let mut asks = Asks::default();
        let mut stream = agent.respond(RunRequest {
            session: Some(session.clone()),
            values: Values::new()
                .with(self.request.context.clone())
                .with(asker(&self.request.context)),
            delivery: Delivery::Streamed,
            stop: self.events.run.stop.clone(),
            ..RunRequest::new(messages)
        });
        stream.follow(self.shared.open.closing());
        while let Some(update) = stream.next().await {
            let update = update?;
            asks.add(&update.contents);
            match snapshots.add(update) {
                Ok(snapshot) => self.events.artifact(snapshot).await,
                Err(error) => {
                    if let Err(second) = stream.close().await {
                        let what = "Failed to close an interrupted A2A agent stream";
                        log_failure(&self.shared.telemetry, what, &second);
                    }
                    return Err(error);
                }
            }
        }
        // Only here the run says that it ended normally.
        let answer = stream.finish().await?;
        // An agent can also say everything only at its end.
        snapshots.add_whole(&answer)?;
        asks.add_whole(&answer);
        Ok((asks, answer.continuation_token.is_some()))
    }

    async fn save(
        &self,
        store: &dyn SessionStore,
        key: &SessionKey,
        session: &Session,
    ) -> Result<(), Stop> {
        store.save(key, session).await.map_err(|error| {
            let what = "Failed to persist A2A agent session";
            log_failure(&self.shared.telemetry, what, &error);
            Stop::failed()
        })
    }

    /// An error that a person can remove with a consent is a pause.
    fn consent_or_failed(&self, error: &Error) -> Result<Outcome, Stop> {
        match consent_requests(error) {
            Some(consents) => consent_outcome(&consents, &self.job.consents)
                .map_err(|error| self.wrong_output(&error)),
            None => Err(self.failed(error)),
        }
    }

    fn failed(&self, error: &Error) -> Stop {
        let what = "A2A agent turn failed";
        self.shared.log(&self.events.run, what, error);
        Stop::failed()
    }

    /// The agent asked for something that no caller can give. The text for it comes from this program and says what to change.
    fn wrong_output(&self, error: &Error) -> Stop {
        if error.kind() != ErrorKind::AgentInvalidResponse {
            return self.failed(error);
        }
        // Safe in a log: `message` is one of the fixed texts of this crate about a wrong question of an agent.
        tracing::error!("A2A agent turn failed: {}", error.message());
        Stop::failed()
    }
}
