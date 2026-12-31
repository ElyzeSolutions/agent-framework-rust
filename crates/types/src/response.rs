//! A whole answer.

use std::collections::BTreeSet;
use std::fmt;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::error::Category;

use crate::{
    Content, Error, ErrorKind, FinishReason, JsonMap, Message, Raw, Result, Role, UsageDetails,
};

/// Data of a provider to continue work that is not finished. Only the provider can read it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ContinuationToken(pub JsonMap);

/// Whether work at the provider goes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationState {
    /// The provider still works.
    InProgress,
    /// The work is finished.
    Terminal,
}

/// The answer of a model.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename = "chat_response")]
pub struct ChatResponse {
    /// The messages.
    #[serde(default)]
    pub messages: Vec<Message>,
    /// The id of the answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_id: Option<String>,
    /// The id of the conversation at the provider.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<String>,
    /// The model that answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// When the answer began.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    /// Why the model stopped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finish_reason: Option<FinishReason>,
    /// The token counts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage_details: Option<UsageDetails>,
    /// The work goes on at the provider. Send this back to continue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation_token: Option<ContinuationToken>,
    /// JSON of the provider. It is not a part of the saved form.
    #[serde(default, skip_serializing)]
    pub additional_properties: JsonMap,
    /// The names of counts that at least one part of the answer did not measure. The total counts them as 0.
    #[serde(skip)]
    pub unmeasured_usage_counts: BTreeSet<String>,
    /// Whether work at the provider goes on.
    #[serde(skip)]
    pub operation_state: Option<OperationState>,
    /// What the provider gave. It is not in JSON.
    #[serde(skip)]
    pub raw: Raw,
}

/// The answer of an agent.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename = "agent_response")]
pub struct AgentResponse {
    /// The messages of this run: calls, results and the answer.
    #[serde(default)]
    pub messages: Vec<Message>,
    /// The id of the last answer of the model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_id: Option<String>,
    /// The id of the agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    /// The model that answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// When the answer began.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    /// Why the model stopped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finish_reason: Option<FinishReason>,
    /// The token counts of all model calls of the run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage_details: Option<UsageDetails>,
    /// The work goes on at the provider. Send this back to continue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation_token: Option<ContinuationToken>,
    /// JSON of the provider or of your program.
    #[serde(default)]
    pub additional_properties: JsonMap,
    /// The names of counts that at least one model call did not measure. The total counts them as 0.
    #[serde(skip)]
    pub unmeasured_usage_counts: BTreeSet<String>,
    /// Whether work at the provider goes on.
    #[serde(skip)]
    pub operation_state: Option<OperationState>,
    /// What the provider gave. It is not in JSON.
    #[serde(skip)]
    pub raw: Raw,
}

impl ChatResponse {
    /// An answer with these messages.
    #[must_use]
    pub fn new(messages: Vec<Message>) -> Self {
        Self {
            messages,
            ..Self::default()
        }
    }

    /// The texts of all messages, one per line, without white space around them.
    #[must_use]
    pub fn text(&self) -> String {
        let texts: Vec<_> = self.messages.iter().map(Message::text).collect();
        texts.join("\n").trim().to_owned()
    }

    /// Reads the final answer as JSON of this type. See [`AgentResponse::parse`].
    ///
    /// # Errors
    ///
    /// The text is not JSON of this type. [`Error::downcast_ref`] finds the error of `serde_json`.
    pub fn parse<T: DeserializeOwned>(&self) -> Result<Option<T>> {
        parse(&self.messages)
    }
}

impl AgentResponse {
    /// An answer with these messages.
    #[must_use]
    pub fn new(messages: Vec<Message>) -> Self {
        Self {
            messages,
            ..Self::default()
        }
    }

    /// The texts of all messages that have one, one per line.
    #[must_use]
    pub fn text(&self) -> String {
        let texts = self.messages.iter().map(Message::text);
        texts
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The parts that a person or the host must answer: approval requests, calls for the host, consents.
    pub fn user_input_requests(&self) -> impl Iterator<Item = &Content> {
        let contents = self.messages.iter().flat_map(|message| &message.contents);
        contents.filter(|content| content.user_input_request)
    }

    /// Reads the final answer as JSON of this type.
    ///
    /// Only the last message of the model with a text counts, so a text before a tool call is not a part of it. There is no value
    /// when the model wrote nothing or refused.
    ///
    /// # Errors
    ///
    /// The text is not JSON of this type. [`Error::downcast_ref`] finds the error of `serde_json`.
    pub fn parse<T: DeserializeOwned>(&self) -> Result<Option<T>> {
        parse(&self.messages)
    }
}

impl From<ChatResponse> for AgentResponse {
    /// The id of the conversation is not for the reader of an agent.
    fn from(response: ChatResponse) -> Self {
        Self {
            messages: response.messages,
            response_id: response.response_id,
            agent_id: None,
            model: response.model,
            created_at: response.created_at,
            finish_reason: response.finish_reason,
            usage_details: response.usage_details,
            continuation_token: response.continuation_token,
            additional_properties: response.additional_properties,
            unmeasured_usage_counts: response.unmeasured_usage_counts,
            operation_state: response.operation_state,
            raw: response.raw,
        }
    }
}

impl From<AgentResponse> for ChatResponse {
    /// For a program that wants the answer of an agent in the form of a model. The id of the agent has no place there.
    fn from(response: AgentResponse) -> Self {
        Self {
            messages: response.messages,
            response_id: response.response_id,
            conversation_id: None,
            model: response.model,
            created_at: response.created_at,
            finish_reason: response.finish_reason,
            usage_details: response.usage_details,
            continuation_token: response.continuation_token,
            additional_properties: response.additional_properties,
            unmeasured_usage_counts: response.unmeasured_usage_counts,
            operation_state: response.operation_state,
            raw: response.raw,
        }
    }
}

/// An answer with one message.
impl From<Message> for ChatResponse {
    fn from(message: Message) -> Self {
        Self::new(vec![message])
    }
}

/// An answer with one message.
impl From<Message> for AgentResponse {
    fn from(message: Message) -> Self {
        Self::new(vec![message])
    }
}

/// The text of the answer.
impl fmt::Display for ChatResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text())
    }
}

/// The text of the answer.
impl fmt::Display for AgentResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text())
    }
}

fn parse<T: DeserializeOwned>(messages: &[Message]) -> Result<Option<T>> {
    let Some(text) = final_text(messages) else {
        return Ok(None);
    };
    serde_json::from_str(&text).map(Some).map_err(|error| {
        let problem = match error.classify() {
            Category::Data => "does not have the expected form",
            _ => "is not valid JSON",
        };
        let message = format!("Response text {problem}: {error}");
        Error::new(ErrorKind::InvalidValue, message).with_source(error)
    })
}

/// The text of the last message of the model that has one. A refusal is not an answer.
pub(crate) fn final_text(messages: &[Message]) -> Option<String> {
    for message in messages
        .iter()
        .rev()
        .filter(|message| message.role == Role::ASSISTANT)
    {
        if message.contents.iter().any(Content::is_refusal) {
            return None;
        }
        let text: String = message
            .contents
            .iter()
            .filter_map(Content::as_text)
            .collect();
        if !text.trim().is_empty() {
            return Some(text);
        }
    }
    None
}

impl Content {
    /// True for a text in which the model refuses to answer.
    #[must_use]
    pub fn is_refusal(&self) -> bool {
        self.as_text().is_some() && self.output_kind().is_some_and(|kind| kind == "refusal")
    }
}
