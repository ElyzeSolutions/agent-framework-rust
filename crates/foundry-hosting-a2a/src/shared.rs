//! What all requests share.

use std::panic::AssertUnwindSafe;
use std::sync::Arc;

use agent_framework_a2a::Modes;
use agent_framework_agent::{SessionKey, SessionStore};
use agent_framework_core::telemetry::Telemetry;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_foundry::toolbox::ConsentOrigins;
use agent_framework_foundry_hosting::{
    AgentSource, HostConfig, LiveConfig, OpenTurns, SessionStores, WorkflowSource, log_failure,
    session_key,
};
use agent_framework_hosting::Turns;
use futures_util::FutureExt as _;

use crate::caller::Caller;
use crate::request::HostedA2ARequest;
use crate::runs::{Run, Runs};
use crate::tasks::Tasks;

pub(crate) struct Shared {
    pub(crate) config: LiveConfig,
    pub(crate) job: Job,
    pub(crate) tasks: Tasks,
    pub(crate) input_modes: Modes,
    pub(crate) output_modes: Modes,
    pub(crate) telemetry: Telemetry,
    pub(crate) runs: Arc<Runs>,
    pub(crate) open: OpenTurns,
}

/// Who does the work of a task.
pub(crate) enum Job {
    Agent(AgentJob),
    /// A new workflow for each task. It has no session.
    Workflow(WorkflowSource<HostedA2ARequest>),
}

pub(crate) struct AgentJob {
    pub(crate) agent: AgentSource<HostedA2ARequest>,
    pub(crate) sessions: Arc<dyn SessionStores>,
    /// The start of the names of the sessions. It is empty in a store of the program.
    pub(crate) names: &'static str,
    pub(crate) consents: ConsentOrigins,
    /// One conversation has one turn at a time.
    pub(crate) turns: Turns<String>,
}

impl AgentJob {
    /// The place of a session.
    pub(crate) fn store(
        &self,
        config: &HostConfig,
        caller: &Caller,
        conversation: &str,
    ) -> Result<(Arc<dyn SessionStore>, SessionKey)> {
        let scope = caller.scope(config)?;
        let scope = scope.as_ref();
        let key = session_key(scope, &format!("{}{conversation}", self.names))?;
        Ok((self.sessions.for_request(scope, &caller.context), key))
    }
}

impl Shared {
    /// Before a run there is nothing to save, so the work can end where it is.
    pub(crate) async fn or_stopped<T>(
        &self,
        run: &Run,
        work: impl Future<Output = Result<T>>,
    ) -> Result<T> {
        let stopped = || Error::new(ErrorKind::Cancelled, "The work was stopped.");
        let work = AssertUnwindSafe(work).catch_unwind();
        tokio::select! {
            biased;
            _ = run.stop.stopped() => Err(stopped()),
            _ = self.open.closing().stopped() => Err(stopped()),
            done = work => done.unwrap_or_else(|_| {
                Err(Error::new(ErrorKind::Agent, "The program stopped in the middle of its work."))
            }),
        }
    }

    /// A run that the caller canceled is no failure.
    pub(crate) fn log(&self, run: &Run, what: &str, error: &Error) {
        if !(run.is_canceled() && error.kind() == ErrorKind::Cancelled) {
            log_failure(&self.telemetry, what, error);
        }
    }
}
