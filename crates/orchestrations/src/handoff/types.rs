//! What a team with handoffs asks a person and tells its reader.

use std::collections::BTreeMap;

use agent_framework_core::IntoMessages;
use agent_framework_core::types::{AgentResponse, Message};
use serde::{Deserialize, Serialize};

use crate::ParticipantName;
use crate::team::data_types;

/// The name of the event with a [`HandoffSentEvent`].
pub const HANDOFF_SENT: &str = "handoff_sent";

/// The instructions that .NET gives to each agent that can give the conversation away. Use them with
/// [`HandoffBuilder::handoff_instructions`](crate::HandoffBuilder::handoff_instructions).
pub const HANDOFF_INSTRUCTIONS: &str = "You are one agent in a multi-agent system. You can hand off the conversation to another agent \
    if appropriate. Handoffs are achieved by calling a handoff function, named in the form `handoff_to_<agent_id>`; the description of \
    the function provides details on the target agent of that handoff. Handoffs between agents are handled seamlessly in the \
    background; never mention or narrate these handoffs in your conversation with the user.";

const USUAL_PROMPT: &str = "User did not respond. Continue assisting autonomously.";
const USUAL_LIMIT: usize = 50;

/// An agent gave the conversation to another one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct HandoffSentEvent {
    /// The agent that had the conversation.
    pub source: String,
    /// The agent that has it now.
    pub target: String,
}

/// An agent answered and gave the conversation to nobody, so it is the turn of the person.
///
/// The answer is a list of messages, see [`HandoffAgentUserRequest::create_response`]. An empty list ends the conversation. The messages
/// count as messages of a user, whatever their role says.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct HandoffAgentUserRequest {
    /// The answer of the agent.
    pub agent_response: AgentResponse,
}

impl HandoffAgentUserRequest {
    /// The answer of an agent, for the person.
    #[must_use]
    pub fn new(agent_response: AgentResponse) -> Self {
        Self { agent_response }
    }

    /// What the person says: a text, a message, or several of them.
    #[must_use]
    pub fn create_response(messages: impl IntoMessages) -> Vec<Message> {
        messages.into_messages()
    }

    /// Ends the conversation.
    #[must_use]
    pub const fn terminate() -> Vec<Message> {
        Vec::new()
    }
}

/// Messages of another agent, or of the person. The agent gets them in its next turn.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Heard {
    pub(super) messages: Vec<Message>,
}

/// Gives the conversation to an agent.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct YourTurn {
    /// The handoffs since the last message of a person.
    pub(super) handoffs: usize,
}

data_types! {
    HandoffSentEvent => "handoff_sent_event"
    HandoffAgentUserRequest => "handoff_agent_user_request"
    Heard => "handoff_messages"
    YourTurn => "handoff_turn"
}

/// What the other agents see of the tools that an agent uses. The texts are always for all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum SharedToolCalls {
    /// Nothing. A call and its result can have data that is only for this agent.
    #[default]
    None,
    /// All calls and their results without the handoffs.
    WithoutHandoffs,
    /// All calls and their results.
    All,
}

/// Lets agents go on without a person, see [`HandoffBuilder::autonomous_mode`](crate::HandoffBuilder::autonomous_mode).
///
/// An agent that gave the conversation to nobody gets a prompt in place of the answer of a person. At the limit it asks the person after
/// all. The usual limit is 50 prompts in one turn.
#[derive(Debug, Clone)]
#[must_use]
pub struct AutonomousMode {
    pub(super) only: Vec<ParticipantName>,
    prompt: String,
    limit: usize,
    pub(super) prompts: BTreeMap<ParticipantName, String>,
    pub(super) limits: BTreeMap<ParticipantName, usize>,
}

impl Default for AutonomousMode {
    fn default() -> Self {
        Self {
            only: Vec::new(),
            prompt: USUAL_PROMPT.to_owned(),
            limit: USUAL_LIMIT,
            prompts: BTreeMap::new(),
            limits: BTreeMap::new(),
        }
    }
}

impl AutonomousMode {
    /// For all agents, with the usual prompt and limit.
    pub fn new() -> Self {
        Self::default()
    }

    /// Only for these agents. An empty list means all.
    pub fn only<N: Into<ParticipantName>>(mut self, agents: impl IntoIterator<Item = N>) -> Self {
        self.only = agents.into_iter().map(Into::into).collect();
        self
    }

    /// Another prompt for all agents.
    pub fn prompt(mut self, prompt: impl Into<String>) -> Self {
        self.prompt = prompt.into();
        self
    }

    /// Another prompt for one agent.
    pub fn prompt_of(
        mut self,
        agent: impl Into<ParticipantName>,
        prompt: impl Into<String>,
    ) -> Self {
        self.prompts.insert(agent.into(), prompt.into());
        self
    }

    /// The most prompts in one turn. With 0, an agent asks the person at once.
    pub const fn turn_limit(mut self, limit: usize) -> Self {
        self.limit = limit;
        self
    }

    /// Another limit for one agent.
    pub fn turn_limit_of(mut self, agent: impl Into<ParticipantName>, limit: usize) -> Self {
        self.limits.insert(agent.into(), limit);
        self
    }

    /// The prompt and the limit of an agent. An agent without this mode has the limit 0.
    pub(super) fn of(&self, agent: &ParticipantName) -> (String, usize) {
        let prompt = self.prompts.get(agent).filter(|prompt| !prompt.is_empty());
        let limit = self.limits.get(agent).copied().unwrap_or(self.limit);
        let is_on = self.only.is_empty() || self.only.contains(agent);
        let prompt = prompt.unwrap_or(&self.prompt).clone();
        (prompt, if is_on { limit } else { 0 })
    }
}
