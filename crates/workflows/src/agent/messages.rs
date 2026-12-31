//! What an agent in a workflow takes and gives.

use agent_framework_core::types::{AgentResponse, Message};
use serde::{Deserialize, Serialize};

use crate::{DataType, WorkflowData};

/// Asks an agent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct AgentExecutorRequest {
    /// The messages. The agent gets them after the ones that wait already.
    pub messages: Vec<Message>,
    /// `false` keeps the messages for the next request, and the agent does not run.
    #[serde(default = "yes")]
    pub should_respond: bool,
}

const fn yes() -> bool {
    true
}

impl AgentExecutorRequest {
    /// Runs the agent with these messages.
    #[must_use]
    pub const fn new(messages: Vec<Message>) -> Self {
        Self {
            messages,
            should_respond: true,
        }
    }

    /// Gives these messages to the agent, which does not run yet.
    #[must_use]
    pub const fn quiet(messages: Vec<Message>) -> Self {
        Self {
            messages,
            should_respond: false,
        }
    }
}

impl WorkflowData for AgentExecutorRequest {
    fn data_type() -> DataType {
        DataType::named("agent_executor_request")
    }
}

/// The answer of an agent to the next executors.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct AgentExecutorResponse {
    /// The executor that ran the agent.
    pub executor_id: String,
    /// The answer.
    pub agent_response: AgentResponse,
    /// The messages that the agent got, and its answer after them.
    pub full_conversation: Vec<Message>,
}

impl AgentExecutorResponse {
    /// The answer of this executor, and the conversation with it.
    #[must_use]
    pub fn new(
        executor_id: impl Into<String>,
        agent_response: AgentResponse,
        full_conversation: Vec<Message>,
    ) -> Self {
        Self {
            executor_id: executor_id.into(),
            agent_response,
            full_conversation,
        }
    }

    /// The same conversation with another text as the answer of the agent.
    ///
    /// An executor between two agents sends this and not a plain text. A plain text would lose the conversation.
    #[must_use]
    pub fn with_text(&self, text: impl Into<String>) -> Self {
        let message = Message::assistant(text);
        let own = self.agent_response.messages.len();
        let before = self.full_conversation.len().saturating_sub(own);
        let earlier = self.full_conversation.iter().take(before).cloned();
        Self {
            executor_id: self.executor_id.clone(),
            agent_response: AgentResponse::new(vec![message.clone()]),
            full_conversation: earlier.chain([message]).collect(),
        }
    }
}

impl WorkflowData for AgentExecutorResponse {
    fn data_type() -> DataType {
        DataType::named("agent_executor_response")
    }
}
