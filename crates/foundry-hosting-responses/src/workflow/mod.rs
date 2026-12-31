//! The host for a workflow.

mod flow;
mod project;
mod replies;
mod snapshot;
mod turn;

use std::fmt;
use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::telemetry::Telemetry;
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_foundry::toolbox::ConsentOrigins;
use agent_framework_foundry_hosting::{
    CheckpointStores, FoundryServer, Protocol, StateStores, WorkflowSource, WorkflowStates,
    WorkflowTurn,
};

pub(crate) use replies::OpenQuestions;

use crate::answer::End;
use crate::common::Common;
use crate::failure::Result as Answered;
use crate::output::Output;
use crate::request::ResponsesRequest;
use crate::server::{Exchange, Handler, Refusal, Sink};
use crate::store::ResponseStore;

/// The most bytes of an answer in the state of its workflow.
const STORED_OUTPUT: usize = 4 * 1024 * 1024;

type Parse =
    dyn Fn(Arc<ResponsesRequest>) -> BoxFuture<'static, Result<WorkflowTurn>> + Send + Sync;

/// Hosts a workflow with the Responses protocol of Microsoft Foundry.
///
/// ```no_run
/// use std::sync::Arc;
///
/// use agent_framework_core::types::Result;
/// use agent_framework_foundry_hosting::{FoundryServer, UriPolicy, WorkflowSource, WorkflowTurn};
/// use agent_framework_foundry_hosting_responses::{ResponsesRequest, ResponsesWorkflowHost};
/// use agent_framework_workflows::Workflow;
/// # fn build() -> Result<Workflow> { unimplemented!() }
///
/// async fn serve() -> Result<()> {
///     let source = WorkflowSource::new(|_: Arc<ResponsesRequest>| async { build() });
///     let host = ResponsesWorkflowHost::new(source, |request| async move {
///         if request.has_workflow_replies() {
///             let replies = request.workflow_replies(&UriPolicy::default())?;
///             return WorkflowTurn::replies(replies);
///         }
///         Ok(WorkflowTurn::input(request.input_text()))
///     });
///     FoundryServer::from_environment()?.with(host)?.run().await
/// }
/// ```
///
/// Each request gets a new workflow. Its state belongs to the user and the sandbox that the service names. An output of an agent becomes
/// items of the answer, and each other output an item `structured_outputs`. A question becomes an approval or a function call, and the next
/// turn answers all open questions together.
///
/// The caller gets the items of a round only after the state of this round is saved. When a turn fails, or its caller leaves, nobody knows
/// which effects it had: the conversation ends, and the caller needs a new one.
#[must_use = "a host does nothing before a server has it"]
pub struct ResponsesWorkflowHost {
    workflow: WorkflowSource<ResponsesRequest>,
    parse: Arc<Parse>,
    checkpoints: Option<Arc<dyn CheckpointStores>>,
    deletes_old: bool,
    recovers: bool,
    stored_output: usize,
    common: Common,
}

impl fmt::Debug for ResponsesWorkflowHost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResponsesWorkflowHost")
            .field("deletes_old", &self.deletes_old)
            .field("recovers", &self.recovers)
            .field("stored_output", &self.stored_output)
            .finish_non_exhaustive()
    }
}

impl ResponsesWorkflowHost {
    /// A host for this workflow. `parse` reads a request: it gives a typed input, or the answers to all open questions.
    ///
    /// An [`InvalidHostedRequest`](agent_framework_foundry_hosting::InvalidHostedRequest) of `parse` goes to the caller, and each other
    /// error only into the log.
    pub fn new<F>(
        workflow: WorkflowSource<ResponsesRequest>,
        parse: impl Fn(Arc<ResponsesRequest>) -> F + Send + Sync + 'static,
    ) -> Self
    where
        F: Future<Output = Result<WorkflowTurn>> + Send + 'static,
    {
        Self {
            workflow,
            parse: Arc::new(move |request| Box::pin(parse(request))),
            checkpoints: None,
            deletes_old: false,
            recovers: false,
            stored_output: STORED_OUTPUT,
            common: Common::default(),
        }
    }

    /// Keeps the checkpoints in another place than the rest of the state.
    pub fn checkpoints(mut self, stores: Arc<dyn CheckpointStores>) -> Self {
        self.checkpoints = Some(stores);
        self
    }

    /// Deletes the state of old turns. The turn before the current one stays. Without it everything stays, so a conversation grows with
    /// each turn, and a caller can still go on from each old answer.
    pub fn delete_old(mut self, is_on: bool) -> Self {
        self.deletes_old = is_on;
        self
    }

    /// Goes on with an answer in the background after a restart, from its last saved round. The work of a round that was not saved
    /// happens again, so its tools must allow this.
    ///
    /// The next request for the answer starts it again. Without this, the answer then says that it failed.
    pub fn recover_background(mut self) -> Self {
        self.recovers = true;
        self
    }

    /// The most bytes of an answer that the state of the workflow keeps for a restart. The default is 4 MiB.
    ///
    /// The caller always gets the whole answer. After a restart, a larger one fails.
    pub fn stored_output(mut self, bytes: usize) -> Self {
        self.stored_output = bytes;
        self
    }
}

crate::common::settings!(ResponsesWorkflowHost);

impl Protocol for ResponsesWorkflowHost {
    fn install(self, server: FoundryServer) -> Result<FoundryServer> {
        if self.stored_output == 0 {
            let text = "The limit of the stored output must be more than 0.";
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        let server = server.serve_workflow("Responses", &self.workflow)?;
        let mut states = WorkflowStates::new(self.common.state(server.config())?);
        if let Some(checkpoints) = self.checkpoints {
            states = states.with_checkpoints(checkpoints);
        }
        let host = Host {
            workflow: self.workflow,
            parse: self.parse,
            states: states.delete_old(self.deletes_old),
            recovers: self.recovers,
            stored_output: self.stored_output,
            origins: self.common.consents.clone(),
            telemetry: self.common.telemetry.clone(),
        };
        self.common.install(server, Arc::new(host))
    }
}

/// What all turns share.
struct Host {
    workflow: WorkflowSource<ResponsesRequest>,
    parse: Arc<Parse>,
    states: WorkflowStates,
    recovers: bool,
    stored_output: usize,
    origins: ConsentOrigins,
    telemetry: Telemetry,
}

impl Handler for Host {
    /// Only the parser of the program knows which fields and items it takes.
    fn check(&self, _: &JsonMap) -> std::result::Result<(), Refusal> {
        Ok(())
    }

    fn can_resume(&self) -> bool {
        self.recovers
    }

    fn turn<'a>(
        &'a self,
        exchange: &'a Exchange,
        output: &'a mut Output,
        sink: &'a Sink,
    ) -> BoxFuture<'a, Answered<End>> {
        Box::pin(turn::turn(self, exchange, output, sink))
    }
}
