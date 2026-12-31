//! A workflow that other parts use like an agent.
//!
//! - `build`: makes the agent.
//! - `host`: what differs between a graph and a function.
//! - `run`: one run. `answers` reads the answers of the caller to open requests.
//! - `show`: what the caller sees of the events of the workflow. `output` reads one output.
//! - `request`: a request of the workflow as a function call.
//! - `owner`: to whom the conversations in a workflow belong.
//! - `talk`: which messages of the session are new for the workflow.
//! - `merge`: joins updates of several agents that ran at the same time.

mod answers;
mod build;
mod host;
mod merge;
mod output;
mod owner;
mod request;
mod run;
mod show;
mod talk;

use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;

use agent_framework_agent::Providers;
use agent_framework_core::{
    Agent, AgentInfo, AgentSetup, AgentStream, ChatOptions, OwnState, RunRequest, StateId, Tool,
};

pub use build::WorkflowAgentBuilder;
use host::Hosted;
pub use request::RequestInfoArguments;
pub use run::{RunCheckpoints, ShowSteps};

use crate::{CheckpointStorage, Workflow};

/// A workflow as an agent, see [`Workflow::as_agent`].
///
/// - The messages of a run are the input of the workflow, with the history of the session before them. A workflow that keeps the
///   conversation itself gets only the part of the history that it does not have, see [`Conversation`](crate::Conversation).
/// - The answer has the outputs and the progress of the workflow. The reader sees only messages of the assistant, without the calls
///   of tools inside of the workflow.
/// - When the workflow asks the outside, the answer has a request for the caller: the own content of an agent, for example an
///   approval, or a call of the function [`REQUEST_FUNCTION`](Self::REQUEST_FUNCTION) with [`RequestInfoArguments`]. The next run
///   gives the answer: an approval, or a function result with the id of the call.
/// - The tools of a run and its values go to all agents of the workflow. Give [`RunValues`](crate::RunValues) with
///   [`Run::value`](agent_framework_core::Run::value) for values of one executor, and [`RunCheckpoints`] to go on from a checkpoint.
/// - With the run value [`ShowSteps`] the stream also tells when a step begins and ends.
/// - Limits, compaction, the observer and the other options of a run belong to one model, so they do nothing here. Middleware of a
///   run is refused: it could be there to protect something.
///
/// The agent of a [`FunctionWorkflow`](crate::FunctionWorkflow) differs in some points, see
/// [`FunctionWorkflow::as_agent`](crate::FunctionWorkflow::as_agent).
///
/// The workflow keeps its state and its open requests itself, so one agent is for one conversation at a time.
#[derive(Clone)]
pub struct WorkflowAgent<W = Workflow>(Arc<Inner<W>>);

struct Inner<W> {
    info: AgentInfo,
    workflow: W,
    providers: Providers,
    storage: Option<Arc<dyn CheckpointStorage>>,
}

impl WorkflowAgent {
    /// The name of the function in a request that has no content of its own.
    pub const REQUEST_FUNCTION: &'static str = "request_info";
}

impl<W> WorkflowAgent<W> {
    /// The workflow.
    #[must_use]
    pub fn workflow(&self) -> &W {
        &self.0.workflow
    }

    /// The context providers.
    #[must_use]
    pub fn providers(&self) -> &Providers {
        &self.0.providers
    }
}

impl<W: Hosted> Agent for WorkflowAgent<W> {
    fn info(&self) -> &AgentInfo {
        &self.0.info
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        run::start(self.clone(), request)
    }

    /// With the ones of the agents inside: a workflow can give its session to them, and a host cannot see them.
    fn provider_keys(&self) -> Vec<String> {
        let own = self.0.providers.iter().map(|one| one.id().to_owned());
        self.with_inner(own, |agent| agent.provider_keys())
    }

    /// The approvals of the agents inside. The workflow keeps its own questions in its state.
    fn approval_keys(&self) -> Vec<String> {
        self.with_inner(std::iter::empty(), |agent| agent.approval_keys())
    }

    /// The handles of the services of the agents inside.
    fn session_keys(&self) -> Vec<String> {
        self.with_inner(std::iter::empty(), |agent| agent.session_keys())
    }

    fn history_keys(&self) -> Vec<String> {
        let own = self.0.providers.histories();
        let own = own.map(|history| history.store.id().to_owned());
        self.with_inner(own, |agent| agent.history_keys())
    }

    fn state_ids(&self) -> Vec<StateId> {
        let mut all = self.0.workflow.state_ids();
        all.extend(self.0.providers.state_ids());
        all
    }

    fn keeps_state(&self) -> bool {
        true
    }

    fn own_state(&self) -> Option<&dyn OwnState> {
        Some(self.workflow())
    }

    /// Nothing. Each agent inside has its own tools, and which of them run is known only in a run.
    fn tools(&self) -> Vec<Tool> {
        Vec::new()
    }

    /// False. The middleware of a request has no place between the agents inside.
    fn runs_middleware(&self) -> bool {
        false
    }

    /// Nothing. The agents inside can keep their messages in different places.
    fn setup(&self) -> Option<AgentSetup> {
        None
    }

    /// Not known, for the same reason as [`setup`](Agent::setup).
    fn service_keeps(&self, _: &ChatOptions) -> Option<bool> {
        None
    }
}

impl<W: Hosted> WorkflowAgent<W> {
    /// The own keys and the ones of the agents inside, each one time.
    fn with_inner(
        &self,
        own: impl Iterator<Item = String>,
        keys: impl Fn(&dyn Agent) -> Vec<String>,
    ) -> Vec<String> {
        let inner = self.0.workflow.agents().into_iter();
        let all: BTreeSet<_> = own.chain(inner.flat_map(|agent| keys(&*agent))).collect();
        all.into_iter().collect()
    }
}

impl<W: Hosted> fmt::Debug for WorkflowAgent<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WorkflowAgent")
            .field("info", &self.0.info)
            .field("workflow", &self.0.workflow.title())
            .finish_non_exhaustive()
    }
}
