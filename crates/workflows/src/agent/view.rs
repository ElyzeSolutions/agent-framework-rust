//! What an agent sees of a message.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::{Message, Role};

use super::{AgentExecutorRequest, AgentExecutorResponse};
use crate::DataValue;

type Filter = Arc<dyn Fn(Vec<Message>) -> Vec<Message> + Send + Sync>;

/// How an [`AgentExecutor`](crate::AgentExecutor) makes the input of its agent out of a message.
///
/// The executor uses it itself. A host that runs the agent in another place uses it to give the agent the same input.
#[derive(Clone, Default)]
pub struct AgentView {
    pub(super) part: Part,
    pub(super) user_turn_last: bool,
}

/// How much of the conversation of another agent this agent sees.
#[derive(Clone, Default)]
pub(super) enum Part {
    #[default]
    All,
    LastAnswer,
    Filter(Filter),
}

impl AgentView {
    /// The messages that the agent gets out of the answer of another agent.
    #[must_use]
    pub fn select(&self, prior: &AgentExecutorResponse) -> Vec<Message> {
        match &self.part {
            Part::All => prior.full_conversation.clone(),
            Part::LastAnswer => prior.agent_response.messages.clone(),
            Part::Filter(filter) => filter(prior.full_conversation.clone()),
        }
    }

    /// True when the agent sees only the answer of the agent before it.
    #[must_use]
    pub const fn is_last_answer_only(&self) -> bool {
        matches!(self.part, Part::LastAnswer)
    }

    /// Reads a message as a request to the agent. `None` when an agent does not take it.
    #[must_use]
    pub fn request(&self, data: &DataValue) -> Option<AgentExecutorRequest> {
        // The same order as the handlers of the executor.
        if let Some(request) = data.get::<AgentExecutorRequest>() {
            return Some(request);
        }
        if let Some(prior) = data.get::<AgentExecutorResponse>() {
            return Some(AgentExecutorRequest::new(self.select(&prior)));
        }
        let messages = if let Some(text) = data.get::<String>() {
            vec![Message::user(text)]
        } else if let Some(message) = data.get::<Message>() {
            vec![message]
        } else if let Some(messages) = data.get::<Vec<Message>>() {
            messages
        } else {
            let texts = data.get::<Vec<String>>()?;
            texts.into_iter().map(Message::user).collect()
        };
        Some(AgentExecutorRequest::new(messages))
    }

    /// The user turn that some model services need after an answer at the end. It is for this call only.
    #[must_use]
    pub fn added_turn(&self, messages: &[Message]) -> Option<Message> {
        let ends_with_answer = messages.last().map(|last| &last.role) == Some(&Role::ASSISTANT);
        (self.user_turn_last && ends_with_answer).then(|| Message::user("please continue."))
    }
}

impl fmt::Debug for AgentView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let part = match self.part {
            Part::All => "all",
            Part::LastAnswer => "last answer",
            Part::Filter(_) => "filter",
        };
        f.debug_struct("AgentView")
            .field("part", &part)
            .field("user_turn_last", &self.user_turn_last)
            .finish()
    }
}
