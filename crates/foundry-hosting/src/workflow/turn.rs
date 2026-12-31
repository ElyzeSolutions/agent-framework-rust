//! What one request asks from a workflow.

use std::collections::BTreeMap;
use std::fmt;

use agent_framework_core::ChatOptions;
use agent_framework_core::types::Result;
use agent_framework_workflows::{DataValue, RunValues, WorkflowData};

use crate::config::wrong;

/// One turn of a workflow: a new input, or the answers to all its open questions.
///
/// ```
/// use agent_framework_foundry_hosting::WorkflowTurn;
/// use agent_framework_workflows::DataValue;
///
/// # fn main() -> Result<(), agent_framework_core::types::Error> {
/// let start = WorkflowTurn::input("Write a report.".to_owned());
/// let answer = WorkflowTurn::replies([("go-on", DataValue::new(true))])?;
/// assert!(WorkflowTurn::replies(Vec::<(String, DataValue)>::new()).is_err());
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
#[non_exhaustive]
pub struct WorkflowTurn {
    /// What the workflow gets.
    pub action: TurnAction,
    /// Options for all agents of the workflow. They go over the ones of each agent, so give only what a caller may choose.
    pub options: ChatOptions,
    /// Options for the agent of one executor. They go over the ones for all agents. The key is the id of the executor.
    pub executor_options: BTreeMap<String, ChatOptions>,
    /// JSON values for the tools and the middleware of the agents. They are in the saved state. The host puts nothing about the user
    /// into them: a tool finds [`RequestContext`](crate::RequestContext) in the Rust values of the run.
    pub values: RunValues,
    /// The caller reads a stream. It counts only for a protocol whose requests do not say it themselves.
    pub stream: bool,
}

/// What the workflow gets in a turn.
#[derive(Clone)]
#[non_exhaustive]
pub enum TurnAction {
    /// A message for the first executor.
    Input(DataValue),
    /// An answer for each open question, by the id of the question.
    Replies(BTreeMap<String, DataValue>),
}

impl WorkflowTurn {
    /// A turn with a new input.
    pub fn input(input: impl WorkflowData) -> Self {
        Self::new(TurnAction::Input(input.into_value()))
    }

    /// A turn with answers. The workflow takes them only when they answer all its open questions.
    ///
    /// # Errors
    ///
    /// There is no answer, an id is empty, or a question has two answers.
    pub fn replies<T: Into<String>>(
        replies: impl IntoIterator<Item = (T, DataValue)>,
    ) -> Result<Self> {
        let mut all = BTreeMap::new();
        let mut is_good = true;
        for (id, reply) in replies {
            let id = id.into();
            is_good &= !id.is_empty();
            is_good &= all.insert(id, reply).is_none();
        }
        if all.is_empty() || !is_good {
            return Err(wrong(
                "The replies of a WorkflowTurn must be a non-empty mapping of request IDs to replies.",
            ));
        }
        Ok(Self::new(TurnAction::Replies(all)))
    }

    fn new(action: TurnAction) -> Self {
        Self {
            action,
            options: ChatOptions::default(),
            executor_options: BTreeMap::new(),
            values: RunValues::new(),
            stream: false,
        }
    }

    /// Adds options for all agents.
    #[must_use]
    pub fn with_options(mut self, options: ChatOptions) -> Self {
        self.options = options;
        self
    }

    /// Adds options for the agent of one executor.
    #[must_use]
    pub fn with_options_for(
        mut self,
        executor_id: impl Into<String>,
        options: ChatOptions,
    ) -> Self {
        self.executor_options.insert(executor_id.into(), options);
        self
    }

    /// Adds values for the tools of the agents.
    #[must_use]
    pub fn with_values(mut self, values: RunValues) -> Self {
        self.values = values;
        self
    }

    /// Says whether the caller reads a stream.
    #[must_use]
    pub const fn with_stream(mut self, stream: bool) -> Self {
        self.stream = stream;
        self
    }
}

/// The words of a person are not for a log.
impl fmt::Debug for WorkflowTurn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let replies = match &self.action {
            TurnAction::Input(_) => 0,
            TurnAction::Replies(replies) => replies.len(),
        };
        f.debug_struct("WorkflowTurn")
            .field("replies", &replies)
            .field("stream", &self.stream)
            .finish_non_exhaustive()
    }
}
