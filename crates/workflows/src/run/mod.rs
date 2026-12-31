//! One run of a workflow.

mod drive;
mod result;

use std::collections::BTreeSet;
use std::sync::Arc;

use agent_framework_core::telemetry::Telemetry;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{
    Agent, BoxFuture, ChatOptions, ResponseStream, StopToken, Tool, Values,
};

pub(crate) use drive::{Hold, Turn, fit_answer};
pub use result::WorkflowResult;

use crate::board::ChooseOptions;
use crate::{CheckpointStorage, DataValue, RunValues, Workflow, WorkflowData, WorkflowEvent};

/// The events of a run while it runs, and its result at the end.
pub type WorkflowStream = ResponseStream<WorkflowEvent, WorkflowResult>;

/// A run that did not start yet. `await` it for the result, or read it as a stream.
///
/// ```
/// # use agent_framework_workflows::{Context, Executor, WorkflowBuilder};
/// # async fn example() -> Result<(), agent_framework_core::types::Error> {
/// # let echo = Executor::function("echo", |text: String, ctx: Context<(), String>| async move {
/// #     ctx.output(text);
/// #     Ok(())
/// # })?;
/// let workflow = WorkflowBuilder::new(&echo).build()?;
/// let result = workflow.run("hello".to_owned()).await?;
/// assert_eq!(result.outputs::<String>(), ["hello"]);
/// # Ok(())
/// # }
/// ```
#[must_use = "a run does nothing before you await it or read its stream"]
pub struct WorkflowRun<W = Workflow> {
    pub(crate) workflow: W,
    pub(crate) message: Option<DataValue>,
    pub(crate) answers: Vec<(String, DataValue)>,
    pub(crate) checkpoint_id: Option<String>,
    cancelled: BTreeSet<String>,
    pub(crate) storage: Option<Arc<dyn CheckpointStorage>>,
    tools: Vec<Tool>,
    run_values: Option<RunValues>,
    values: Values,
    options: Option<ChooseOptions>,
    pub(crate) caller: Caller,
    pub(crate) stop: Option<StopToken>,
}

/// The place of the session in the facts of a checkpoint.
pub(crate) const SESSION: &str = "session_id";

/// Who starts a run.
#[derive(Debug, Clone, Default)]
pub(crate) enum Caller {
    /// The program itself. It can answer every question.
    #[default]
    Program,
    /// The user of an agent, in the session with this id. Only the session that got a question can answer it.
    Session(Option<String>),
}

impl Caller {
    /// Refuses a caller when the open questions belong to another session.
    pub(crate) fn check(&self, owner: Option<&str>) -> Result<()> {
        match self {
            Self::Session(own) if own.as_deref() != owner => Err(Error::new(
                ErrorKind::AgentInvalidRequest,
                "The workflow waits for the answer to a question of another session. Use an agent of its own for each session.",
            )),
            Self::Program | Self::Session(_) => Ok(()),
        }
    }

    /// The session that gets the next questions.
    pub(crate) fn owner(&self, before: Option<String>) -> Option<String> {
        match self {
            Self::Program => before,
            Self::Session(own) => own.clone(),
        }
    }
}

/// The kinds of workflow that can run. Only this crate has them.
pub trait Runs: Clone + Send + Sync + Sized + 'static {
    /// The name for a log.
    fn title(&self) -> &str;

    /// Starts the run.
    fn start(run: WorkflowRun<Self>, streaming: bool) -> WorkflowStream;
}

impl WorkflowRun {
    /// Takes back open requests. The executor that asked decides what this means. The same run cannot answer them.
    pub fn cancel<T: Into<String>>(mut self, request_ids: impl IntoIterator<Item = T>) -> Self {
        self.cancelled
            .extend(request_ids.into_iter().map(Into::into));
        self
    }

    /// Gives tools to all agents of the workflow for this run.
    pub fn tools(mut self, tools: impl IntoIterator<Item = Tool>) -> Self {
        self.tools.extend(tools);
        self
    }

    /// Gives JSON values to the agents of the workflow. They stay for the runs that answer or continue, also in another process, until
    /// a run gives others or a new message starts without any.
    pub fn values(mut self, values: RunValues) -> Self {
        self.run_values = Some(values);
        self
    }

    /// Gives options to the agents of the workflow for this run. They go over the ones of each agent.
    ///
    /// The function gets the id of the executor and its agent, also for the workflows inside of this one. No checkpoint keeps the
    /// options.
    pub fn options<F>(mut self, choose: F) -> Self
    where
        F: Fn(&str, &dyn Agent) -> ChatOptions + Send + Sync + 'static,
    {
        self.options = Some(Arc::new(choose));
        self
    }

    /// Gives the options of another run.
    pub(crate) fn choose_options(mut self, choose: Option<ChooseOptions>) -> Self {
        self.options = choose;
        self
    }
}

impl<W: Runs> WorkflowRun<W> {
    pub(crate) fn new(workflow: &W, message: Option<DataValue>) -> Self {
        Self {
            workflow: workflow.clone(),
            message,
            answers: Vec::new(),
            checkpoint_id: None,
            cancelled: BTreeSet::new(),
            storage: None,
            tools: Vec::new(),
            run_values: None,
            values: Values::new(),
            options: None,
            caller: Caller::Program,
            stop: None,
        }
    }

    /// Gives a Rust value to all agents of the workflow for this run. Tools and middleware find it by its type. A function finds it in
    /// [`RunContext::values`](crate::RunContext::values). It is never in a checkpoint, so it can hold a secret or a connection.
    pub fn value<T: Clone + Send + Sync + 'static>(mut self, value: T) -> Self {
        self.values = self.values.with(value);
        self
    }

    /// Gives all these Rust values, in place of the ones that the run has until now. A host has them from its own caller.
    pub fn typed_values(mut self, values: Values) -> Self {
        self.values = values;
        self
    }

    /// Takes the values of the run. The switches of the workflow count when the run has none.
    pub(crate) fn take_run_values(&mut self, telemetry: Option<&Telemetry>) -> Values {
        let values = std::mem::take(&mut self.values);
        match telemetry {
            Some(own) if values.get::<Telemetry>().is_none() => values.with(own.clone()),
            _ => values,
        }
    }

    /// Answers an open request. The workflow goes on when the run starts. A second answer to the same request replaces the first one.
    pub fn answer(mut self, request_id: impl Into<String>, answer: impl WorkflowData) -> Self {
        let (request_id, answer) = (request_id.into(), answer.into_value());
        match self.answers.iter_mut().find(|(id, _)| *id == request_id) {
            Some((_, earlier)) => *earlier = answer,
            None => self.answers.push((request_id, answer)),
        }
        self
    }

    /// Goes on from a checkpoint, also from one of another process.
    ///
    /// When the restore fails, the workflow is as it was before, and its open requests still take answers. Only an executor with a
    /// function that restores its state can keep a part of the new one, when it cannot save its state, or when the workflow never worked
    /// before. The error names it: then build the workflow again.
    ///
    /// Restore again when you drop the run in the middle of the restore, because some executors can have the new state then.
    pub fn checkpoint(mut self, checkpoint_id: impl Into<String>) -> Self {
        self.checkpoint_id = Some(checkpoint_id.into());
        self
    }

    /// Uses this storage for this run, and not the one of the workflow.
    pub fn storage(mut self, storage: Arc<dyn CheckpointStorage>) -> Self {
        self.storage = Some(storage);
        self
    }

    /// Stops the run when this token stops.
    pub fn stop(mut self, token: &StopToken) -> Self {
        self.stop = Some(token.clone());
        self
    }

    /// Runs and gives each event at once. Agents give each part of their answer.
    pub fn stream(self) -> WorkflowStream {
        W::start(self, true)
    }

    /// Runs and gives the events. Without `streaming`, each agent gives its answer in one piece.
    pub(crate) fn events(self, streaming: bool) -> WorkflowStream {
        W::start(self, streaming)
    }

    /// Says who starts the run.
    pub(crate) fn caller(mut self, caller: Caller) -> Self {
        self.caller = caller;
        self
    }

    pub(crate) fn check(&self) -> Result<()> {
        let invalid = |text| Err(Error::new(ErrorKind::InvalidValue, text));
        let has_message = self.message.is_some();
        if has_message && !(self.answers.is_empty() && self.cancelled.is_empty()) {
            return invalid("Cannot provide both a message and responses. Use one or the other.");
        }
        if has_message && self.checkpoint_id.is_some() {
            return invalid(
                "Cannot provide both a message and a checkpoint. Use one or the other.",
            );
        }
        let nothing = self.answers.is_empty() && self.cancelled.is_empty();
        if !has_message && nothing && self.checkpoint_id.is_none() {
            return invalid(
                "Must provide at least one of: a message (new run), responses (send responses), or a checkpoint (resume).",
            );
        }
        Ok(())
    }
}

impl<W: Runs> IntoFuture for WorkflowRun<W> {
    type Output = Result<WorkflowResult>;
    type IntoFuture = BoxFuture<'static, Self::Output>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(W::start(self, false).finish())
    }
}

impl<W: Runs> std::fmt::Debug for WorkflowRun<W> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkflowRun")
            .field("workflow", &self.workflow.title())
            .finish_non_exhaustive()
    }
}
