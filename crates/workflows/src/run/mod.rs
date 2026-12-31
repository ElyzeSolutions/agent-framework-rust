//! One run of a workflow.

mod drive;
mod result;

use std::collections::BTreeSet;
use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{BoxFuture, ResponseStream, StopToken, Tool};

pub use result::WorkflowResult;

use crate::{CheckpointStorage, DataValue, Workflow, WorkflowData, WorkflowEvent};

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
pub struct WorkflowRun {
    workflow: Workflow,
    message: Option<DataValue>,
    answers: Vec<(String, DataValue)>,
    checkpoint_id: Option<String>,
    cancelled: BTreeSet<String>,
    storage: Option<Arc<dyn CheckpointStorage>>,
    tools: Vec<Tool>,
    stop: Option<StopToken>,
}

impl WorkflowRun {
    pub(crate) fn new(workflow: &Workflow, message: Option<DataValue>) -> Self {
        Self {
            workflow: workflow.clone(),
            message,
            answers: Vec::new(),
            checkpoint_id: None,
            cancelled: BTreeSet::new(),
            storage: None,
            tools: Vec::new(),
            stop: None,
        }
    }

    /// Answers an open request. The workflow goes on when the run starts.
    pub fn answer(mut self, request_id: impl Into<String>, answer: impl WorkflowData) -> Self {
        self.answers.push((request_id.into(), answer.into_value()));
        self
    }

    /// Takes back open requests. The executor that asked decides what this means.
    pub fn cancel<T: Into<String>>(mut self, request_ids: impl IntoIterator<Item = T>) -> Self {
        self.cancelled
            .extend(request_ids.into_iter().map(Into::into));
        self
    }

    /// Goes on from a checkpoint, also from one of another process.
    pub fn checkpoint(mut self, checkpoint_id: impl Into<String>) -> Self {
        self.checkpoint_id = Some(checkpoint_id.into());
        self
    }

    /// Uses this storage for this run, and not the one of the workflow.
    pub fn storage(mut self, storage: Arc<dyn CheckpointStorage>) -> Self {
        self.storage = Some(storage);
        self
    }

    /// Gives tools to all agents of the workflow for this run.
    pub fn tools(mut self, tools: impl IntoIterator<Item = Tool>) -> Self {
        self.tools.extend(tools);
        self
    }

    /// Stops the run when this token stops.
    pub fn stop(mut self, token: &StopToken) -> Self {
        self.stop = Some(token.clone());
        self
    }

    /// Runs and gives each event at once. Agents give each part of their answer.
    pub fn stream(self) -> WorkflowStream {
        self.start(true)
    }

    fn check(&self) -> Result<()> {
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

impl IntoFuture for WorkflowRun {
    type Output = Result<WorkflowResult>;
    type IntoFuture = BoxFuture<'static, Self::Output>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(self.start(false).finish())
    }
}

impl std::fmt::Debug for WorkflowRun {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkflowRun")
            .field("workflow", &self.workflow.name())
            .finish_non_exhaustive()
    }
}
