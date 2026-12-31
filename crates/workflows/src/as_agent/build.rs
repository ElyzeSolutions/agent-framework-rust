//! Makes an agent out of a workflow.

use std::sync::Arc;

use agent_framework_agent::Providers;
use agent_framework_core::types::{Error, ErrorKind, Message, Result};
use agent_framework_core::{AgentInfo, ContextProvider};
use uuid::Uuid;

use super::{Inner, WorkflowAgent};
use crate::{CheckpointStorage, DataType, Workflow, WorkflowData as _};

/// Collects the settings of a [`WorkflowAgent`].
#[derive(Clone)]
#[must_use = "`build` makes the agent"]
pub struct WorkflowAgentBuilder {
    workflow: Workflow,
    info: AgentInfo,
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
        let id = Uuid::new_v4().simple().to_string();
        let id = id.get(..8).unwrap_or_default();
        WorkflowAgentBuilder {
            workflow: self.clone(),
            info: AgentInfo {
                id: format!("WorkflowAgent_{id}").into(),
                name: Some(self.name().into()),
                description: self.description().map(Into::into),
            },
            providers: Vec::new(),
            storage: None,
        }
    }
}

impl WorkflowAgentBuilder {
    /// Sets the id. Without one, the agent gets a new one.
    pub fn id(mut self, id: impl Into<Arc<str>>) -> Self {
        self.info.id = id.into();
        self
    }

    /// Sets the name.
    pub fn name(mut self, name: impl Into<Arc<str>>) -> Self {
        self.info.name = Some(name.into());
        self
    }

    /// Says what the agent is for. Another agent reads it when this one is its tool.
    pub fn description(mut self, description: impl Into<Arc<str>>) -> Self {
        self.info.description = Some(description.into());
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
    /// - The first executor does not take a list of messages.
    /// - Two context providers have one id.
    pub fn build(self) -> Result<WorkflowAgent> {
        let messages = DataType::list(Message::data_type());
        let types = self.workflow.input_types();
        if !types.iter().any(|one| messages.fits(one)) {
            return Err(Error::new(
                ErrorKind::InvalidValue,
                "Workflow's start executor cannot handle list[Message]: it needs a handler for `Vec<Message>`.",
            ));
        }
        Ok(WorkflowAgent(Arc::new(Inner {
            info: self.info,
            workflow: self.workflow,
            providers: Providers::new(self.providers)?,
            storage: self.storage,
        })))
    }
}
