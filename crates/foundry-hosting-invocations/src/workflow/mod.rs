//! The host for a workflow.

mod answer;
mod frame;
mod held;
mod snapshot;
mod turn;

use std::fmt;
use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::telemetry::Telemetry;
use agent_framework_core::types::Result;
use agent_framework_foundry::toolbox::ConsentOrigins;
use agent_framework_foundry_hosting::{
    CheckpointStores, FoundryServer, Protocol, StateStores, WorkflowSource, WorkflowStates,
    WorkflowTurn,
};
use serde_json::Value;

use crate::common::{Common, Settings, install};
use crate::host::{default_state, wrong};
use crate::request::InvocationRequest;

/// The most bytes of the frames that one turn keeps.
const STORED_OUTPUT: usize = 4 * 1024 * 1024;

type Parse =
    dyn Fn(Arc<InvocationRequest>) -> BoxFuture<'static, Result<WorkflowTurn>> + Send + Sync;

/// Hosts a workflow with the Invocations protocol of Microsoft Foundry.
///
/// ```no_run
/// use std::sync::Arc;
///
/// use agent_framework_core::types::Result;
/// use agent_framework_foundry_hosting::{FoundryServer, WorkflowSource, WorkflowTurn};
/// use agent_framework_foundry_hosting_invocations::{InvocationRequest, InvocationsWorkflowHost};
/// use agent_framework_workflows::Workflow;
/// # fn build() -> Result<Workflow> { unimplemented!() }
///
/// async fn serve() -> Result<()> {
///     let source = WorkflowSource::new(|_: Arc<InvocationRequest>| async { build() });
///     let host = InvocationsWorkflowHost::new(source, |request| async move {
///         let text: String = request.json()?;
///         Ok(WorkflowTurn::input(text))
///     });
///     FoundryServer::from_environment()?.with(host)?.run().await
/// }
/// ```
///
/// The answer is `{"output": [...]}`, or a stream of the events `output`, `request_info` and `done`. An output has the fields `data` and
/// `executor_id`, and a question has `data`, `request_id` and `source_executor_id`. The next turn answers all open questions together.
///
/// Each session has one conversation with the workflow. A question goes to the caller only after the state is saved, so its answer always
/// finds it. When a turn fails, or its caller leaves, nobody knows which effects it had: the conversation ends, and the caller needs a new
/// session. A second request with the same call id gets the same answer again, and nothing runs.
#[must_use = "a host does nothing before a server has it"]
pub struct InvocationsWorkflowHost {
    workflow: WorkflowSource<InvocationRequest>,
    parse: Arc<Parse>,
    state: Option<Arc<dyn StateStores>>,
    checkpoints: Option<Arc<dyn CheckpointStores>>,
    deletes_old: bool,
    stored_output: usize,
    settings: Settings,
}

impl fmt::Debug for InvocationsWorkflowHost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InvocationsWorkflowHost")
            .field("deletes_old", &self.deletes_old)
            .field("stored_output", &self.stored_output)
            .finish_non_exhaustive()
    }
}

impl InvocationsWorkflowHost {
    /// A host for this workflow. `parse` reads a request: it gives a typed input, or the answers to all open questions, and it says
    /// whether the caller reads a stream.
    ///
    /// An [`InvalidHostedRequest`](agent_framework_foundry_hosting::InvalidHostedRequest) of `parse` goes to the caller, and each other
    /// error only into the log.
    pub fn new<F>(
        workflow: WorkflowSource<InvocationRequest>,
        parse: impl Fn(Arc<InvocationRequest>) -> F + Send + Sync + 'static,
    ) -> Self
    where
        F: Future<Output = Result<WorkflowTurn>> + Send + 'static,
    {
        Self {
            workflow,
            parse: Arc::new(move |request| Box::pin(parse(request))),
            state: None,
            checkpoints: None,
            deletes_old: false,
            stored_output: STORED_OUTPUT,
            settings: Settings::default(),
        }
    }

    /// Keeps the conversations in these state stores. Without them, the host uses files on your own machine. In the service it needs
    /// them.
    pub fn state(mut self, stores: Arc<dyn StateStores>) -> Self {
        self.state = Some(stores);
        self
    }

    /// Keeps the checkpoints in another place than the rest of the state.
    pub fn checkpoints(mut self, stores: Arc<dyn CheckpointStores>) -> Self {
        self.checkpoints = Some(stores);
        self
    }

    /// Deletes the state of old turns. The turn before the current one stays. Without it everything stays, so a session grows with each
    /// turn, and each old call can still get its answer again.
    pub fn delete_old(mut self, is_on: bool) -> Self {
        self.deletes_old = is_on;
        self
    }

    /// The most bytes of the frames that one turn keeps. The default is 4 MiB.
    ///
    /// A longer answer still goes to its caller. Only the questions and what comes after them are kept then, so a second request with the
    /// same call id can get the error `replay_unavailable`. What comes after the first question must wait until the state is saved, so a
    /// turn with more than this after a question fails.
    pub fn stored_output(mut self, bytes: usize) -> Self {
        self.stored_output = bytes;
        self
    }

    /// The places of the pages for a consent. A turn that shows a link to another place fails.
    pub fn consent_origins(mut self, origins: ConsentOrigins) -> Self {
        self.settings.consents = origins;
        self
    }

    /// The description of the API for `GET /invocations/docs/openapi.json`.
    pub fn openapi(mut self, description: Value) -> Self {
        self.settings.openapi = Some(description);
        self
    }

    /// The most bytes of a body. The default is 20 MiB.
    pub fn largest_body(mut self, bytes: usize) -> Self {
        self.settings.limits.body = bytes;
        self
    }

    /// Other switches than the ones of the process. They say whether the text of an error can be in the log.
    pub fn telemetry(mut self, telemetry: Telemetry) -> Self {
        self.settings.telemetry = telemetry;
        self
    }
}

impl Protocol for InvocationsWorkflowHost {
    fn install(self, server: FoundryServer) -> Result<FoundryServer> {
        if self.stored_output == 0 {
            return Err(wrong("The limit `stored_output` must be more than 0."));
        }
        let server = server.serve_workflow("Invocations", &self.workflow)?;
        let config = server.config().clone();
        let mut states = WorkflowStates::new(default_state(self.state, &config)?);
        if let Some(checkpoints) = self.checkpoints {
            states = states.with_checkpoints(checkpoints);
        }
        let host = Host {
            common: Common::new(config, self.settings),
            workflow: self.workflow,
            parse: self.parse,
            states: states.delete_old(self.deletes_old),
            stored_output: self.stored_output,
        };
        Ok(install(server, host))
    }
}

/// What all requests share.
struct Host {
    common: Common,
    workflow: WorkflowSource<InvocationRequest>,
    parse: Arc<Parse>,
    states: WorkflowStates,
    stored_output: usize,
}
