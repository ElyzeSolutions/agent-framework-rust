//! The door of the runner to its executors.

use std::sync::Arc;

use agent_framework_core::Tool;

use crate::board::{Board, RunFacts};
use crate::{Designation, RequestInfo, State, WorkflowEvent, WorkflowMessage};

/// Collects what executors do: messages, events, requests and changes of the state.
///
/// A [`Workflow`](crate::Workflow) has one inside. Make one of your own to run single executors or edges without the runner of this
/// crate, for example as steps of a durable service. All clones are the same context.
#[derive(Clone, Default)]
pub struct RunnerContext {
    pub(crate) board: Arc<Board>,
    pub(crate) facts: Arc<RunFacts>,
}

impl RunnerContext {
    /// An empty context.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Tells the executors that the reader wants each part at once.
    #[must_use]
    pub fn streaming(mut self, streaming: bool) -> Self {
        self.change(|facts| facts.streaming = streaming);
        self
    }

    /// Gives tools to the agents for this run only.
    #[must_use]
    pub fn tools(mut self, tools: Vec<Tool>) -> Self {
        self.change(|facts| facts.tools = tools);
        self
    }

    /// Sorts the outputs of the executors.
    #[must_use]
    pub fn designation(mut self, designation: Designation) -> Self {
        self.change(|facts| facts.designation = Arc::new(designation));
        self
    }

    /// Puts the texts of errors into the events of failures, or keeps them out. Without this call the switch for private data of the
    /// [`Telemetry`](agent_framework_core::telemetry::Telemetry) decides.
    #[must_use]
    pub fn sensitive_data(mut self, allowed: bool) -> Self {
        self.change(|facts| facts.sensitive = Some(allowed));
        self
    }

    /// Gives a Rust value to the executors, as [`WorkflowRun::value`](crate::WorkflowRun::value) does.
    #[must_use]
    pub fn value<T: Clone + Send + Sync + 'static>(mut self, value: T) -> Self {
        self.change(|facts| facts.values = std::mem::take(&mut facts.values).with(value));
        self
    }

    fn change(&mut self, change: impl FnOnce(&mut RunFacts)) {
        change(Arc::make_mut(&mut self.facts));
    }

    /// The shared state. The caller commits its changes.
    #[must_use]
    pub fn state(&self) -> &State {
        &self.board.state
    }

    /// Adds a message for the next round.
    pub fn send(&self, message: WorkflowMessage) {
        self.board.send(message);
    }

    /// Takes all messages that wait, in the order in which they were sent.
    #[must_use]
    pub fn take_messages(&self) -> Vec<WorkflowMessage> {
        self.board.take_messages()
    }

    /// Takes all events that nobody read yet.
    #[must_use]
    pub fn take_events(&self) -> Vec<WorkflowEvent> {
        std::iter::from_fn(|| self.board.next_event()).collect()
    }

    /// All open requests to the outside.
    #[must_use]
    pub fn requests(&self) -> Vec<RequestInfo> {
        self.board.requests()
    }
}

impl std::fmt::Debug for RunnerContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunnerContext")
            .field("state", &self.board.state)
            .finish_non_exhaustive()
    }
}
