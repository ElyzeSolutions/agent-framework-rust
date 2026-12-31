//! The host for a workflow.

mod output;
mod turn;

use std::fmt;
use std::sync::Arc;

use agent_framework_a2a::protocol::AgentCard;
use agent_framework_a2a::server::TaskStore;
use agent_framework_core::telemetry::Telemetry;
use agent_framework_core::types::Result;
use agent_framework_foundry_hosting::{FoundryServer, Protocol, StateStores, WorkflowSource};

use crate::install::Parts;
use crate::request::HostedA2ARequest;
use crate::shared::Job;

pub(crate) use turn::work;

/// Hosts a workflow with the A2A protocol in Microsoft Foundry.
///
/// ```no_run
/// use std::sync::Arc;
///
/// use agent_framework_a2a::protocol::AgentCard;
/// use agent_framework_core::types::Result;
/// use agent_framework_foundry_hosting::{FoundryServer, StateStores, WorkflowSource};
/// use agent_framework_foundry_hosting_a2a::{A2AWorkflowHost, HostedA2ARequest};
/// use agent_framework_workflows::{Context, Executor, WorkflowBuilder};
///
/// async fn serve(card: AgentCard, state: Arc<dyn StateStores>) -> Result<()> {
///     let workflow = WorkflowSource::new(|_: Arc<HostedA2ARequest>| async {
///         let echo = Executor::function("echo", |text: String, ctx: Context<(), String>| async move {
///             ctx.output(text);
///             Ok(())
///         })?;
///         WorkflowBuilder::new(&echo).build()
///     });
///     let host = A2AWorkflowHost::new(workflow, card).state(state);
///     FoundryServer::from_environment()?.with(host)?.run().await
/// }
/// ```
///
/// Each message starts a new workflow, and each task runs one time to its end. The first executor takes one type, and exactly one part
/// of the message must fit it: a text for a `String`, bytes for a `Vec<u8>`, and a `data` part for each other type. Plain JSON of any form
/// and the messages of the framework are no input for a caller from outside. The outputs become one artifact.
///
/// A workflow that asks the outside for something fails its task, because nobody can answer. Several tasks of one conversation can run
/// at the same time, and they share nothing.
#[must_use = "a host does nothing before a server has it"]
pub struct A2AWorkflowHost {
    workflow: WorkflowSource<HostedA2ARequest>,
    parts: Parts,
}

impl fmt::Debug for A2AWorkflowHost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("A2AWorkflowHost")
            .field("card", &self.parts.card.name)
            .finish_non_exhaustive()
    }
}

impl A2AWorkflowHost {
    /// A host that builds a new workflow for each task, with its card.
    pub fn new(workflow: WorkflowSource<HostedA2ARequest>, card: AgentCard) -> Self {
        let parts = Parts {
            card,
            state: None,
            tasks: None,
            telemetry: Telemetry::process().clone(),
        };
        Self { workflow, parts }
    }

    /// Keeps the tasks in these state stores. In the service the host needs them. Without them, the tasks are in memory.
    pub fn state(mut self, stores: Arc<dyn StateStores>) -> Self {
        self.parts.state = Some(stores);
        self
    }

    /// Keeps the tasks in a store of the program. It sees each id with a hash of the owner in front.
    pub fn task_store(mut self, store: Arc<dyn TaskStore>) -> Self {
        self.parts.tasks = Some(store);
        self
    }

    /// Other switches than the ones of the process. They say whether the text of an error can be in the log.
    pub fn telemetry(mut self, telemetry: Telemetry) -> Self {
        self.parts.telemetry = telemetry;
        self
    }
}

impl Protocol for A2AWorkflowHost {
    fn install(self, server: FoundryServer) -> Result<FoundryServer> {
        let server = server.serve_workflow("A2A", &self.workflow)?;
        self.parts.install(server, Job::Workflow(self.workflow))
    }
}
