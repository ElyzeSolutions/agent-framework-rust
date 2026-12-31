//! A run that can wait for a person, for its client.

use std::fmt;

use agent_framework_core::types::{Error, ErrorKind, Result};
use serde::Deserialize;
use serde_json::{Value, json};

use super::handle::READ;
use super::{DurableClient, RemoteAgent, RunHandle};
use crate::backend::{OrchestrationInfo, RunFailure, RunPhase, RunStart};
use crate::invalid;
use crate::names::AgentSessionId;
use crate::orchestration::ready::{self, NAME, Start, VERSION};
use crate::orchestration::{CANCEL, DECISION, DecidedRun, Decision, Decisions, RunStatus};
use crate::request::DurableRunRequest;
use crate::session::DurableSession;
use crate::state::text_digest;

/// A run that can wait for a person.
///
/// The run does not need this value. After a restart, [`RemoteAgent::decided_handle`] makes a new one from the address of the
/// conversation and the id of the first request.
#[derive(Clone)]
pub struct DecidedHandle {
    client: DurableClient,
    run: String,
    address: AgentSessionId,
    correlation_id: String,
}

/// How far a run with decisions is.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum DecidedState {
    /// The agent works, or the run waits for a person.
    Running(RunStatus),
    /// The run ended.
    Ended(Box<DecidedRun>),
    /// There is no end with an answer: the agent refused the request, or somebody ended the instance in the scheduler.
    Failed {
        /// How the instance ended.
        phase: RunPhase,
        /// Why.
        failure: Option<RunFailure>,
    },
}

impl RemoteAgent {
    /// Starts a run that waits for a person after each open request, and does not wait for its end.
    ///
    /// The workers need [`register_decided_runs`](crate::orchestration::register_decided_runs). A second start with the same request
    /// id in the same session does not run again, and finds the first run.
    ///
    /// # Errors
    ///
    /// The request is not valid, the session belongs to another agent, or the scheduler did not take the request.
    pub async fn start_decided(
        &self,
        request: &DurableRunRequest,
        session: Option<&DurableSession>,
        decisions: Decisions,
    ) -> Result<DecidedHandle> {
        let address = self.address(session)?;
        let input = Start {
            session: address.to_string(),
            request: request.to_json()?,
            decisions,
            rounds: 0,
        };
        let handle = self.decided_handle(address, request.correlation_id.as_str())?;
        let mut start = RunStart::new(handle.run.as_str(), NAME, Some(json!(input)));
        VERSION.clone_into(&mut start.version);
        match self.client.backend.start(start).await {
            // The scheduler also refuses an id that is in use.
            Err(error)
                if error.kind() != ErrorKind::InvalidValue || handle.state().await?.is_none() =>
            {
                Err(error)
            }
            _ => Ok(handle),
        }
    }

    /// Finds a run with decisions again.
    ///
    /// # Errors
    ///
    /// The id is blank, or the conversation belongs to another agent.
    pub fn decided_handle(
        &self,
        address: AgentSessionId,
        correlation_id: impl Into<String>,
    ) -> Result<DecidedHandle> {
        let correlation_id = correlation_id.into();
        if correlation_id.trim().is_empty() {
            return Err(invalid("The correlation id must have a character."));
        }
        let address = address.checked_for(&self.name)?;
        Ok(DecidedHandle {
            client: self.client.clone(),
            run: run_id(&address, &correlation_id),
            address,
            correlation_id,
        })
    }
}

/// The same for the same request, so a second start finds the first one. It does not show the id of the program.
fn run_id(address: &AgentSessionId, correlation_id: &str) -> String {
    let both = json!([address.to_string(), correlation_id]).to_string();
    format!(
        "{NAME}-{}",
        text_digest(&both).get(..32).unwrap_or_default()
    )
}

impl DecidedHandle {
    /// The id of the instance in the scheduler.
    #[must_use]
    pub fn run_id(&self) -> &str {
        &self.run
    }

    /// The conversation.
    #[must_use]
    pub fn address(&self) -> &AgentSessionId {
        &self.address
    }

    /// The id of the first request.
    #[must_use]
    pub fn correlation_id(&self) -> &str {
        &self.correlation_id
    }

    /// Looks one time. `None`: nobody knows this run.
    ///
    /// # Errors
    ///
    /// The scheduler did not answer, or another program wrote something that cannot be read.
    pub async fn look(&self) -> Result<Option<DecidedState>> {
        let state = self.state().await?;
        state.map(|state| self.read(state)).transpose()
    }

    /// Waits until the run needs a person or ended, as long as [`Polling`](super::Polling) says. Then it gives what it saw last, so
    /// the agent can still be at work.
    ///
    /// `known`: the last status that the caller saw. A run that still has the same open requests is no news. Give it after a
    /// [`decide`](Self::decide).
    ///
    /// # Errors
    ///
    /// As for [`Self::look`], when the last look had one.
    pub async fn wait(&self, known: Option<&RunStatus>) -> Result<Option<DecidedState>> {
        let mut last = Ok(None);
        for pause in self.client.polling.pauses() {
            tokio::time::sleep(pause).await;
            let look = tokio::time::timeout(READ, self.look()).await;
            last = look.unwrap_or_else(|_| {
                let text = "The scheduler does not answer.";
                Err(Error::new(ErrorKind::TimedOut, text))
            });
            let is_news = match &last {
                Ok(Some(DecidedState::Running(status))) => {
                    !status.requests.is_empty() && Some(status) != known
                }
                Ok(None) => false,
                Ok(Some(_)) => true,
                // A scheduler can come back. Another error stays.
                Err(error) => error.kind() == ErrorKind::InvalidValue,
            };
            if is_news {
                break;
            }
        }
        last
    }

    /// Sends the decision of a person. `false`: nobody waits for it, because the request has a decision already or the run ended.
    ///
    /// Your program checks the right of the person before. `true` says that the run gets the decision. When two of them come at the
    /// same time, the first one counts: the next status shows what is still open.
    ///
    /// # Errors
    ///
    /// Nobody knows this run, or the scheduler did not take the decision.
    pub async fn decide(&self, decision: &Decision) -> Result<bool> {
        let is_open = match self.known().await? {
            DecidedState::Running(status) => {
                let mut open = status.requests.iter();
                open.any(|open| open.request_id == decision.request_id)
            }
            _ => false,
        };
        if !is_open {
            return Ok(false);
        }
        self.send(DECISION, serde_json::to_value(decision)?).await
    }

    /// Ends the run. The open requests stay in the conversation, and no tool of them runs.
    ///
    /// With a [channel](DurableClient::with_live) the turn that works now stops, too. Without one it comes to its end first, and when
    /// it needs no person, the run ends with its answer. A second cancel, or one after the end, is no error.
    ///
    /// # Errors
    ///
    /// Nobody knows this run, or the scheduler did not take the cancel.
    pub async fn cancel(&self) -> Result<()> {
        let DecidedState::Running(status) = self.known().await? else {
            return Ok(());
        };
        // The event is the safe way, so it goes first. The channel is only quicker.
        self.send(CANCEL, Value::Null).await?;
        if self.client.live.is_some() && status.requests.is_empty() {
            let turn = self.turn(status.turn)?;
            if let Err(error) = turn.stop().await {
                tracing::warn!(kind = ?error.kind(), "a durable turn runs on after the cancel of its run");
            }
        }
        Ok(())
    }

    /// A turn of this run.
    fn turn(&self, id: String) -> Result<RunHandle> {
        let agent = self.client.agent(self.address.name.as_str())?;
        agent.handle(self.address.clone(), id)
    }

    async fn known(&self) -> Result<DecidedState> {
        let state = self.look().await?;
        state.ok_or_else(|| invalid("Nobody knows this run with decisions."))
    }

    /// `false`: the run ended before the event came.
    async fn send(&self, event: &str, content: Value) -> Result<bool> {
        let sent = self.client.backend.raise(&self.run, event, Some(content));
        let Err(error) = sent.await else {
            return Ok(true);
        };
        let state = self.state().await?;
        if state.is_some_and(|state| state.phase.is_final()) {
            return Ok(false);
        }
        Err(error)
    }

    async fn state(&self) -> Result<Option<OrchestrationInfo>> {
        self.client.backend.run(&self.run).await
    }

    fn read(&self, state: OrchestrationInfo) -> Result<DecidedState> {
        match state.phase {
            RunPhase::Completed => {
                let run = ready::read(state.output)?;
                Ok(DecidedState::Ended(Box::new(run)))
            }
            phase if phase.is_final() => Ok(DecidedState::Failed {
                phase,
                failure: state.failure,
            }),
            _ => {
                let Some(status) = state.status else {
                    return Ok(DecidedState::Running(self.first()));
                };
                let status = RunStatus::deserialize(status)
                    .map_err(|_| invalid("The status of the run with decisions cannot be read."))?;
                Ok(DecidedState::Running(status))
            }
        }
    }

    /// The status before a worker took the run.
    fn first(&self) -> RunStatus {
        RunStatus {
            phase: "running".to_owned(),
            session: self.address.to_string(),
            turn: self.correlation_id.clone(),
            requests: Vec::new(),
            expires_at: None,
        }
    }
}

impl fmt::Debug for DecidedHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DecidedHandle")
            .field("run", &self.run)
            .field("address", &self.address)
            .field("correlation_id", &self.correlation_id)
            .finish_non_exhaustive()
    }
}
