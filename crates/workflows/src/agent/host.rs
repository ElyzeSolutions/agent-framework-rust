//! The agent inside of an executor, for an executor with rules of its own.

use std::sync::Arc;

use agent_framework_core::types::{Message, Result};
use agent_framework_core::{Agent, Session};

use super::AgentExecutorContext;
use super::executor::Shared;
use super::memory::AgentMemory;

/// The agent inside of an executor, and what the executor remembers for it.
///
/// [`AgentExecutor::on_turn`](crate::AgentExecutor::on_turn) and [`AgentExecutor::parts`](crate::AgentExecutor::parts) give it. All
/// clones are the same host. Everything here is in the checkpoints of the workflow.
#[derive(Clone)]
pub struct AgentHost(pub(super) Arc<Shared>);

impl AgentHost {
    /// The id of the executor.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.0.id
    }

    /// The agent.
    #[must_use]
    pub fn agent(&self) -> &Arc<dyn Agent> {
        &self.0.agent
    }

    /// The messages that the agent has not got yet.
    #[must_use]
    pub fn waiting(&self) -> Vec<Message> {
        self.0.memory().cache.clone()
    }

    /// Adds messages that the agent gets in its next turn.
    pub fn add(&self, messages: impl IntoIterator<Item = Message>) {
        self.0.memory().cache.extend(messages);
    }

    /// Takes the messages that wait. The agent does not get them any more.
    #[must_use]
    pub fn take_waiting(&self) -> Vec<Message> {
        std::mem::take(&mut self.0.memory().cache)
    }

    /// The conversation that the executor remembers.
    #[must_use]
    pub fn conversation(&self) -> Vec<Message> {
        self.0.memory().conversation.clone()
    }

    /// Adds messages to the conversation that the executor remembers. The agent does not see them.
    pub fn remember(&self, messages: impl IntoIterator<Item = Message>) {
        self.0.memory().conversation.extend(messages);
    }

    /// Forgets everything: messages, conversation, open questions and the session of the agent. The agent starts again with an empty
    /// session.
    pub fn reset(&self) {
        *self.0.memory() = AgentMemory::new(Session::new());
    }

    /// Gives the turn to the agent, as a request does.
    ///
    /// # Errors
    ///
    /// The agent failed.
    pub async fn take_turn(&self, ctx: &AgentExecutorContext) -> Result<()> {
        match &self.0.turn {
            Some(turn) => turn(self.clone(), ctx.clone()).await,
            None => self.usual_turn(ctx).await,
        }
    }
}

impl std::fmt::Debug for AgentHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("AgentHost").field(&self.id()).finish()
    }
}
