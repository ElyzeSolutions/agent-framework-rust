//! A workflow that can run.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{Agent, StateId};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::board::Board;
use crate::checkpoint::checkpoint_error;
use crate::graph::Settings;
use crate::run::fit_answer;
use crate::runner::{Engine, RunnerContext};
use crate::{
    CheckpointStorage, DataType, DataValue, Designation, Executor, RequestInfo, RunState,
    WorkflowCheckpoint, WorkflowData, WorkflowGraph, WorkflowMessage, WorkflowRun,
};

/// A checked graph that can run, see [`WorkflowBuilder`](crate::WorkflowBuilder).
///
/// All clones are the same workflow. It has one run at a time and keeps its shared state between runs.
#[derive(Clone)]
pub struct Workflow(pub(crate) Arc<Inner>);

pub(crate) struct Inner {
    id: String,
    name: String,
    pub(crate) settings: Settings,
    pub(crate) graph: WorkflowGraph,
    pub(crate) designation: Arc<Designation>,
    pub(crate) signature_hash: String,
    pub(crate) board: Arc<Board>,
    pub(crate) engine: Engine,
}

impl Workflow {
    pub(crate) fn new(
        graph: WorkflowGraph,
        designation: Designation,
        settings: Settings,
    ) -> Result<Self> {
        let name = settings.name.clone();
        let engine = Engine::new(&graph, settings.max_iterations)?;
        Ok(Self(Arc::new(Inner {
            id: Uuid::new_v4().to_string(),
            name: name.unwrap_or_else(|| format!("WorkflowBuilder-{}", Uuid::new_v4())),
            signature_hash: graph.signature_hash(),
            settings,
            graph,
            designation: Arc::new(designation),
            board: Arc::new(Board::default()),
            engine,
        })))
    }

    /// True when both values are the same workflow, not only two with the same name and the same graph.
    #[must_use]
    pub fn is_same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// Runs the workflow with a new message. See [`WorkflowRun`].
    pub fn run(&self, message: impl WorkflowData) -> WorkflowRun {
        WorkflowRun::new(self, Some(message.into_value()))
    }

    /// Goes on with answers to open requests, or from a checkpoint. See [`WorkflowRun`].
    pub fn resume(&self) -> WorkflowRun {
        WorkflowRun::new(self, None)
    }

    /// What the workflow does now.
    #[must_use]
    pub fn status(&self) -> RunState {
        self.0.engine.progress().status
    }

    /// Where the workflow keeps its checkpoints, when a run names no other place.
    #[must_use]
    pub fn storage(&self) -> Option<&Arc<dyn CheckpointStorage>> {
        self.0.settings.storage.as_ref()
    }

    /// The last checkpoint that this workflow saved or restored.
    #[must_use]
    pub fn last_checkpoint_id(&self) -> Option<String> {
        self.0.engine.progress().last_checkpoint.clone()
    }

    /// The checkpoint that the last run saved by itself. `None` when it saved none, or when it only restored one.
    ///
    /// A host that pauses at a request keeps this id for the next call.
    #[must_use]
    pub fn new_checkpoint_id(&self) -> Option<String> {
        let progress = self.0.engine.progress();
        let last = progress.last_checkpoint.clone();
        let old = last == progress.baseline || last == progress.restored;
        last.filter(|_| !old)
    }

    /// The requests that wait for an answer.
    #[must_use]
    pub fn open_requests(&self) -> Vec<RequestInfo> {
        self.0.board.requests()
    }

    /// Checks an answer as a run does it, before anything happens: its type, a handler that reads it, and the rules of the executor
    /// that asked. A text is a good answer where a content is needed.
    ///
    /// # Errors
    ///
    /// There is no such open request, or the answer does not fit it.
    pub fn check_open_answer(&self, request_id: &str, answer: &DataValue) -> Result<()> {
        let open = self.open_requests();
        let request = open.iter().find(|one| one.request_id == request_id);
        let request = request.ok_or_else(|| {
            let text = format!("Response provided for unknown request ID: {request_id}");
            Error::new(ErrorKind::InvalidValue, text)
        })?;
        self.try_answer(request, answer)
    }

    /// The same for a request that the caller has. It can also be one of a checkpoint that no run restored yet. When an executor of an
    /// inner workflow asked, its own rules are only known after the restore, so the run checks them.
    ///
    /// # Errors
    ///
    /// The answer does not fit the request.
    pub fn try_answer(&self, request: &RequestInfo, answer: &DataValue) -> Result<()> {
        self.check_reply(request, &fit_answer(answer, &request.response_type))
    }

    /// The same for an answer that has its last form.
    pub(crate) fn check_reply(&self, request: &RequestInfo, answer: &DataValue) -> Result<()> {
        let (found, wanted) = (answer.data_type(), &request.response_type);
        let readable = match self.graph().executor(&request.source_executor_id) {
            Some(executor) if executor.can_answer(request.data.data_type(), wanted) => {
                let message = WorkflowMessage::answer(request.clone(), answer.clone());
                executor.can_handle(&message)
            }
            // Nobody reads the answer, so only its type counts.
            _ => true,
        };
        if found.can_fit(wanted) && readable {
            let open = self.asker(request);
            // A request of a checkpoint is not open yet. It says itself who asked.
            let source = open.or_else(|| self.graph().executor(&request.source_executor_id));
            return source.map_or(Ok(()), |source| source.check_answer(request, answer));
        }
        let id = &request.request_id;
        let text =
            format!("Response type mismatch for request ID {id}: expected {wanted}, got {found}");
        Err(Error::new(ErrorKind::InvalidValue, text))
    }

    /// Asks the executor behind an open request of an outer workflow whether the answer is good.
    pub(crate) fn check_answer(&self, request: &RequestInfo, answer: &DataValue) -> Result<()> {
        let source = self.asker(request);
        source.map_or(Ok(()), |source| source.check_answer(request, answer))
    }

    /// The executor behind an open request. An outer workflow shows the request under its own executor, and this one knows who asked.
    fn asker(&self, request: &RequestInfo) -> Option<&Executor> {
        let open = self.open_requests();
        let own = open
            .iter()
            .find(|one| one.request_id == request.request_id)?;
        self.graph().executor(&own.source_executor_id)
    }

    /// Forgets the messages that a run left between two executors, when somebody dropped the run in the middle. Then the workflow takes
    /// a new message again. The state and the open requests stay.
    ///
    /// # Errors
    ///
    /// The workflow works now.
    pub fn forget_messages(&self) -> Result<()> {
        // The lock stays until the end, so no run starts in between.
        let progress = self.0.engine.progress();
        if progress.running {
            return Err(Error::new(
                ErrorKind::Workflow,
                "Workflow is running; its messages are in use.",
            ));
        }
        self.0.board.take_messages();
        self.0.engine.empty_joins();
        Ok(())
    }

    fn context(&self) -> RunnerContext {
        RunnerContext {
            board: Arc::clone(&self.0.board),
            ..RunnerContext::default()
        }
    }

    /// Everything that the workflow holds, for the checkpoint of an outer workflow.
    pub(crate) async fn capture(&self) -> Result<WorkflowCheckpoint> {
        let Inner { name, graph, .. } = &*self.0;
        let (signature, context) = (&self.0.signature_hash, self.context());
        let engine = &self.0.engine;
        engine.capture(name, graph, signature, &context).await
    }

    /// Takes back what [`Workflow::capture`] gave, for a workflow inside of another one.
    pub(crate) async fn take_back(&self, checkpoint: WorkflowCheckpoint) -> Result<()> {
        self.apply(checkpoint, &self.context()).await
    }

    /// Replaces everything that the workflow holds with a checkpoint.
    pub(crate) async fn apply(
        &self,
        checkpoint: WorkflowCheckpoint,
        context: &RunnerContext,
    ) -> Result<()> {
        let Inner { graph, engine, .. } = &*self.0;
        // Two workflows can have equal graphs and mean different things. A workflow without a name of its author cannot tell.
        let (own, saved) = (self.0.settings.name.as_ref(), &checkpoint.workflow_name);
        let is_equal = checkpoint.graph_signature_hash == self.0.signature_hash;
        if is_equal && own.is_some_and(|own| own != saved) {
            return Err(checkpoint_error(format!(
                "The checkpoint belongs to the workflow '{saved}', not to '{}'.",
                self.name()
            )));
        }
        // Few runs restore, so the others do not carry the room for it.
        Box::pin(engine.restore(checkpoint, graph, &self.0.signature_hash, context)).await
    }

    /// The id of this instance. Another process that builds the same workflow gets another id.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.0.id
    }

    /// The name. Without a name of the author it is random, so checkpoints of it cannot be used in another process.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.0.name
    }

    /// The name that the author gave.
    #[must_use]
    pub fn given_name(&self) -> Option<&str> {
        self.0.settings.name.as_deref()
    }

    /// What the workflow is for.
    #[must_use]
    pub fn description(&self) -> Option<&str> {
        self.0.settings.description.as_deref()
    }

    /// The most rounds of one run.
    #[must_use]
    pub fn max_iterations(&self) -> usize {
        self.0.settings.max_iterations
    }

    /// The graph.
    #[must_use]
    pub fn graph(&self) -> &WorkflowGraph {
        &self.0.graph
    }

    /// The executor that gets the input.
    #[must_use]
    pub fn start_id(&self) -> &str {
        self.0.graph.start_id()
    }

    /// Which executors give the outputs.
    #[must_use]
    pub fn designation(&self) -> &Designation {
        &self.0.designation
    }

    /// The memories that a run of the workflow uses, see [`Executor::state_ids`]. Two workflows with the same one share what a person
    /// wrote.
    #[must_use]
    pub fn state_ids(&self) -> Vec<StateId> {
        let all = self.0.graph.executors().iter();
        all.flat_map(Executor::state_ids).collect()
    }

    /// The agents of all executors, also of the workflows inside of them.
    #[must_use]
    pub fn agents(&self) -> Vec<&Arc<dyn Agent>> {
        let mut all = Vec::new();
        for executor in self.0.graph.executors() {
            all.extend(executor.agents());
            all.extend(executor.workflow().map_or_default(Self::agents));
        }
        all
    }

    /// The executors whose outputs are outputs of the workflow.
    #[must_use]
    pub fn output_executors(&self) -> Vec<&Executor> {
        let all = self.0.graph.executors().iter();
        all.filter(|one| self.0.designation.is_output(one.id()))
            .collect()
    }

    /// The executors whose outputs are progress.
    #[must_use]
    pub fn intermediate_executors(&self) -> Vec<&Executor> {
        let all = self.0.graph.executors().iter();
        all.filter(|one| self.0.designation.is_intermediate(one.id()))
            .collect()
    }

    /// What the workflow takes as input.
    #[must_use]
    pub fn input_types(&self) -> Vec<DataType> {
        let start = self.0.graph.executor(self.start_id());
        start.map_or_default(Executor::input_types)
    }

    /// What the workflow gives as output.
    #[must_use]
    pub fn output_types(&self) -> Vec<DataType> {
        let mut types = Vec::new();
        for executor in self.output_executors() {
            for one in executor.workflow_output_types() {
                if !types.contains(&one) {
                    types.push(one);
                }
            }
        }
        types
    }

    /// The fingerprint of the graph. A checkpoint fits only a graph with the same one.
    #[must_use]
    pub fn signature_hash(&self) -> &str {
        &self.0.signature_hash
    }

    /// The description of the workflow for a person or another program.
    #[must_use]
    pub fn to_json(&self) -> Value {
        let graph = &self.0.graph;
        let groups: Vec<Value> = graph
            .groups()
            .iter()
            .map(crate::EdgeGroup::to_json)
            .collect();
        let executors: serde_json::Map<String, Value> = graph
            .executors()
            .iter()
            .map(|one| (one.id().to_owned(), one.to_json()))
            .collect();
        let designation = &self.0.designation;
        let intermediates = designation
            .outputs
            .as_ref()
            .map(|_| &designation.intermediates);
        let mut json = json!({
            "name": self.name(),
            "id": self.id(),
            "start_executor_id": self.start_id(),
            "max_iterations": self.max_iterations(),
            "edge_groups": groups,
            "executors": executors,
            "output_executors": designation.outputs,
            "intermediate_executors": intermediates,
        });
        if let (Some(description), Value::Object(fields)) = (self.description(), &mut json) {
            fields.insert("description".to_owned(), description.into());
        }
        json
    }
}

impl fmt::Debug for Workflow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Workflow")
            .field("name", &self.0.name)
            .field("graph", &self.0.graph)
            .finish_non_exhaustive()
    }
}
