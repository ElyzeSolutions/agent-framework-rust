//! Makes an agent out of a workflow.

use std::sync::Arc;

use super::host::Hosted;
use super::{Inner, WorkflowAgent};
use crate::{CheckpointStorage, FunctionWorkflow, Workflow};
use agent_framework_agent::Providers;
use agent_framework_core::types::Result;
use agent_framework_core::{AgentInfo, ContextProvider};

/// Collects the settings of a [`WorkflowAgent`].
#[derive(Clone)]
#[must_use = "`build` makes the agent"]
pub struct WorkflowAgentBuilder<W = Workflow> {
    workflow: W,
    id: Option<Arc<str>>,
    name: Arc<str>,
    description: Option<Arc<str>>,
    providers: Vec<Arc<dyn ContextProvider>>,
    storage: Option<Arc<dyn CheckpointStorage>>,
}

impl Workflow {
    /// Makes an agent out of this workflow. It has the name and the description of the workflow.
    ///
    /// ```
    /// # use agent_framework_core::{AgentExt as _, Session, types::{Message, Result}};
    /// # use agent_framework_workflows::{Context, Executor, WorkflowBuilder};
    /// # async fn example() -> Result<()> {
    /// let count = Executor::function("count", |messages: Vec<Message>, ctx: Context<(), String>| async move {
    ///     ctx.output(format!("{} messages", messages.len()));
    ///     Ok(())
    /// })?;
    /// let agent = WorkflowBuilder::new(&count).name("counter").build()?.as_agent().build()?;
    /// let session = Session::new();
    /// agent.run("One").session(&session).await?;
    /// let answer = agent.run("Two").session(&session).await?;
    /// assert_eq!(answer.text(), "3 messages");
    /// # Ok(())
    /// # }
    /// # tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(example()).unwrap();
    /// ```
    pub fn as_agent(&self) -> WorkflowAgentBuilder {
        WorkflowAgentBuilder::new(self, self.name(), self.description())
    }
}

impl FunctionWorkflow {
    /// Makes an agent out of this workflow, like [`Workflow::as_agent`], with these differences:
    ///
    /// - A function that takes `Vec<Message>` gets the messages of the run with the history before them. One that takes text gets the
    ///   text of the new messages. For another type, this text must be the JSON of the value.
    /// - A question comes to the caller as an approval of a call of `request_info`, with the id of the request. The arguments are
    ///   `request_id` and `data`. Answer it with a function result with this id. For a question that waits for a `bool` or a content,
    ///   an approval is an answer, too.
    /// - A run without an answer starts the function again, also when a question is open.
    /// - A function has no place for the tools and the values of a run. They are not used.
    ///
    /// ```
    /// # use agent_framework_core::{AgentExt as _, types::Result};
    /// # use agent_framework_workflows::{FunctionWorkflow, RunContext};
    /// # async fn example() -> Result<()> {
    /// let double = |number: i64, _: RunContext| async move { Ok(number * 2) };
    /// let agent = FunctionWorkflow::builder("double", double).build().as_agent().build()?;
    /// assert_eq!(agent.run("21").await?.text(), "42");
    /// # Ok(())
    /// # }
    /// # tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(example()).unwrap();
    /// ```
    pub fn as_agent(&self) -> WorkflowAgentBuilder<Self> {
        WorkflowAgentBuilder::new(self, self.name(), self.description())
    }
}

impl<W: Hosted> WorkflowAgentBuilder<W> {
    fn new(workflow: &W, name: &str, description: Option<&str>) -> Self {
        Self {
            workflow: workflow.clone(),
            id: None,
            name: name.into(),
            description: description.map(Into::into),
            providers: Vec::new(),
            storage: None,
        }
    }

    /// Sets the id. Without one, the agent of a graph gets a new one, and the agent of a function gets one from its name.
    pub fn id(mut self, id: impl Into<Arc<str>>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// Sets the name.
    pub fn name(mut self, name: impl Into<Arc<str>>) -> Self {
        self.name = name.into();
        self
    }

    /// Says what the agent is for. Another agent reads it when this one is its tool.
    pub fn description(mut self, description: impl Into<Arc<str>>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Adds a context provider or a [`History`](agent_framework_core::History) behind the ones that are there. Its messages and its
    /// tools go to the workflow. A workflow has no place for its instructions and its middleware.
    ///
    /// Without a history that loads messages, the session keeps the conversation.
    pub fn provider(self, provider: impl ContextProvider + 'static) -> Self {
        self.shared_provider(Arc::new(provider))
    }

    /// Adds a context provider that other agents use too.
    pub fn shared_provider(mut self, provider: Arc<dyn ContextProvider>) -> Self {
        self.providers.push(provider);
        self
    }

    /// Uses this storage for all runs, and not the one of the workflow.
    pub fn checkpoints(mut self, storage: Arc<dyn CheckpointStorage>) -> Self {
        self.storage = Some(storage);
        self
    }

    /// Makes the agent.
    ///
    /// # Errors
    ///
    /// - The first executor of a graph does not take a list of messages.
    /// - Two context providers have one id.
    pub fn build(self) -> Result<WorkflowAgent<W>> {
        self.workflow.check()?;
        let id = self.id.unwrap_or_else(|| W::agent_id(&self.name).into());
        Ok(WorkflowAgent(Arc::new(Inner {
            info: AgentInfo {
                id,
                name: Some(self.name),
                description: self.description,
            },
            workflow: self.workflow,
            providers: Providers::new(self.providers)?,
            storage: self.storage,
        })))
    }
}
