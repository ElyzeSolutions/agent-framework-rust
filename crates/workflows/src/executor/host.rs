//! What a host needs that runs the executors of a workflow itself, for example as the steps of a durable service.

use agent_framework_core::types::Result;
use serde::{Deserialize, Serialize};

use super::{Executor, SubWorkflow};
use crate::{AgentView, DataValue, RequestInfo, RunnerContext, WorkflowMessage};

/// One message on its way into one executor.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Delivery {
    /// The message. After a fan-in it has the list of all collected messages.
    pub message: WorkflowMessage,
    /// The executors that sent it.
    pub sources: Vec<String>,
}

impl Delivery {
    /// A delivery from the source that the message names.
    #[must_use]
    pub fn new(message: WorkflowMessage) -> Self {
        let sources = vec![message.source_id.clone()];
        Self { message, sources }
    }
}

impl Executor {
    /// Runs the handler for one message. What the handler sends, yields, asks and changes is in the context after it, also when it
    /// failed. The caller commits the changes of the shared state.
    ///
    /// # Errors
    ///
    /// No handler takes the message, or the handler failed.
    #[doc(hidden)]
    pub async fn run(&self, delivery: Delivery, context: &RunnerContext) -> Result<()> {
        self.execute(delivery, &context.board, &context.facts).await
    }

    /// Asks the executor about an answer to one of its requests, see
    /// [`ExecutorBuilder::check_answers`](crate::ExecutorBuilder::check_answers).
    ///
    /// # Errors
    ///
    /// The executor does not want the answer.
    #[doc(hidden)]
    pub fn check_answer(&self, request: &RequestInfo, answer: &DataValue) -> Result<()> {
        let check = self.0.check.as_ref();
        check.map_or(Ok(()), |check| check(request, answer))
    }

    /// True when the executor has a state of its own, so that its messages must run one after the other. A host saves the state with
    /// [`Executor::save_state`].
    #[doc(hidden)]
    #[must_use]
    pub fn keeps_state(&self) -> bool {
        self.0.save.is_some() || !self.0.memories.is_empty()
    }

    /// The settings of the workflow inside, when the executor is a [`SubWorkflow`].
    #[doc(hidden)]
    #[must_use]
    pub fn sub_workflow(&self) -> Option<&SubWorkflow> {
        self.0.nested.as_ref()
    }

    /// How the agent inside sees a message. `None` when the executor has no agent, or when it has handlers or turns of its own: then
    /// only the executor itself knows what it does.
    #[doc(hidden)]
    #[must_use]
    pub fn agent_view(&self) -> Option<&AgentView> {
        self.0.agent_view.as_ref()
    }
}
