//! What the outside gets from an agent and gives back.

use std::collections::BTreeMap;

use agent_framework_core::Session;
use agent_framework_core::types::{Content, Message, Role};
use agent_framework_workflows::{DataType, DataValue, WorkflowData};
use serde::{Deserialize, Serialize};

/// The answer of an agent, with the question for more input. Answer it with an [`AgentExternalInputResponse`].
///
/// `messages` can have the question whether a tool of the agent can run. Then a message with the answer to it is necessary.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct AgentExternalInputRequest {
    /// The id of the question. The run of the workflow uses the same one.
    pub request_id: String,
    /// The name of the agent.
    pub agent_name: String,
    /// The text of its answer.
    pub agent_response: String,
    /// The number of rounds with the outside before this one.
    #[serde(default)]
    pub iteration: u64,
    /// The messages of its answer.
    #[serde(default)]
    pub messages: Vec<Message>,
    /// The calls of tools that have no result yet.
    #[serde(default)]
    pub function_calls: Vec<Content>,
}

impl WorkflowData for AgentExternalInputRequest {
    fn data_type() -> DataType {
        DataType::named("agent_external_input_request")
    }
}

/// More input for an agent. A plain text is an answer, too.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AgentExternalInputResponse {
    /// What the user wrote.
    pub user_input: String,
    /// More messages for the conversation. They come before the text. Messages with the role `system` or `developer` are left out: an
    /// answer gives no instructions to the agent.
    #[serde(default)]
    pub messages: Vec<Message>,
    /// The results of open calls of tools, by the id of the call. They come first.
    #[serde(default)]
    pub function_results: BTreeMap<String, Content>,
}

impl AgentExternalInputResponse {
    /// An answer with a text.
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            user_input: text.into(),
            ..Self::default()
        }
    }

    /// The results of the tools as one message, and the messages without instructions. An answer can come from outside of the program.
    pub(super) fn all_messages(&self) -> Vec<Message> {
        let is_allowed =
            |message: &&Message| ![Role::SYSTEM, Role::DEVELOPER].contains(&message.role);
        let messages = self.messages.iter().filter(is_allowed);
        let left_out = self.messages.len() - messages.clone().count();
        if left_out > 0 {
            // Safe in a log: `left_out` is a number.
            tracing::warn!(
                left_out,
                "instructions in an answer from outside were left out"
            );
        }
        let results: Vec<Content> = self.function_results.values().cloned().collect();
        let results = (!results.is_empty()).then(|| Message::new(Role::TOOL, results));
        results.into_iter().chain(messages.cloned()).collect()
    }
}

impl WorkflowData for AgentExternalInputResponse {
    fn data_type() -> DataType {
        let own = DataType::named("agent_external_input_response");
        DataType::OneOf(vec![own, String::data_type()])
    }

    fn from_value(value: &DataValue) -> Option<Self> {
        if let Some(response) = value.downcast_ref::<Self>() {
            return Some(response.clone());
        }
        match value.to_json().ok()? {
            serde_json::Value::String(text) => Some(Self::text(text)),
            json => serde_json::from_value(json).ok(),
        }
    }
}

/// What the action remembers while it waits.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Rounds {
    pub(super) agent_name: String,
    /// The number of the next round, from 1.
    pub(super) iteration: u64,
    #[serde(default)]
    pub(super) conversation: Option<String>,
    /// The session of an agent that waits for a decision about a tool. Then it goes on also without `externalLoop`. The session has the
    /// record of the question, and only a tool with this record runs.
    #[serde(default)]
    pub(super) waiting: Option<Session>,
}

impl Rounds {
    /// Each question has its own place, so two questions of one workflow do not mix.
    pub(super) fn key(request_id: &str) -> String {
        format!("_external_loop_state:{request_id}")
    }
}
