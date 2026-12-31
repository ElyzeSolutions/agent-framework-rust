//! What a caller sends to a durable agent.

mod compose;
mod format;
mod options;

pub(crate) use compose::check_can_travel;
pub(crate) use format::write as write_format;
pub(crate) use options::{read as read_options, write as write_options};

use std::fmt;

use agent_framework_core::ResponseFormat;
use agent_framework_core::types::{Error, JsonMap, Result, Role};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{invalid, time};

const NO_CONTEXT: &str = "contextMessages must be a list of message objects.";

/// One request to a durable agent.
///
/// The JSON form is the one of the Python version. Only the form of the answer is another one: Python sends the name of a Python
/// class, and this version sends the JSON schema. `Debug` shows no text of the conversation.
#[derive(Clone, PartialEq, Deserialize)]
#[serde(try_from = "Wire")]
pub struct DurableRunRequest {
    /// The text for the agent.
    pub message: String,
    /// The caller's name for this request. The agent answers one id only once: a second request with it gets the first answer.
    pub correlation_id: String,
    /// Who wrote the text.
    pub role: Role,
    /// How a host answers over HTTP: `text` or `json`.
    pub answer_as: String,
    /// The form of the answer of the model.
    pub response_format: Option<ResponseFormat>,
    /// The agent may call its tools.
    pub enable_tool_calls: bool,
    /// The caller waits for the answer.
    pub wait_for_response: bool,
    /// When the caller made the request. An orchestration takes the time of its context.
    pub created_at: Option<DateTime<Utc>>,
    /// The orchestration that made the request.
    pub orchestration_id: Option<String>,
    /// More options for the agent.
    pub options: JsonMap,
    /// Messages that come before the text, in their JSON form.
    pub context_messages: Option<Vec<JsonMap>>,
    /// One id for each of these messages. The agent takes a message with a known id only once.
    pub context_message_ids: Option<Vec<String>>,
}

impl DurableRunRequest {
    /// A request of a user, with tools, whose caller waits.
    ///
    /// # Errors
    ///
    /// The correlation id is blank.
    pub fn new(message: impl Into<String>, correlation_id: impl Into<String>) -> Result<Self> {
        let request = Self {
            message: message.into(),
            correlation_id: correlation_id.into(),
            role: Role::USER,
            answer_as: "text".to_owned(),
            response_format: None,
            enable_tool_calls: true,
            wait_for_response: true,
            created_at: None,
            orchestration_id: None,
            options: JsonMap::new(),
            context_messages: None,
            context_message_ids: None,
        };
        request.check()?;
        Ok(request)
    }

    /// Sets who wrote the text. Letters become small, and a blank name is `user`.
    #[must_use]
    pub fn with_role(mut self, role: &str) -> Self {
        self.role = read_role(role);
        self
    }

    /// Checks the request. The fields are open, so a host does it before it sends a request and before it runs one.
    ///
    /// # Errors
    ///
    /// The correlation id is blank, or the ids of the context do not belong to its messages.
    pub fn check(&self) -> Result<()> {
        if self.correlation_id.trim().is_empty() {
            return Err(invalid("correlationId must be a non-empty string."));
        }
        let messages = self.context_messages.as_deref();
        let is_id = |message: &JsonMap| {
            let id = message.get("message_id");
            id.is_none_or(|id| id.is_null() || id.is_string())
        };
        if !messages.unwrap_or_default().iter().all(is_id) {
            return Err(invalid(
                "contextMessages.message_id must be a string or None.",
            ));
        }
        if let Some(ids) = &self.context_message_ids
            && (messages.is_none_or(|messages| messages.len() != ids.len())
                || ids.iter().any(|id| id.trim().is_empty()))
        {
            return Err(invalid(
                "contextMessageIds must contain one non-empty, nonblank occurrence ID per context message.",
            ));
        }
        Ok(())
    }

    /// The JSON for the scheduler.
    ///
    /// # Errors
    ///
    /// The request is not valid, see [`DurableRunRequest::check`].
    pub fn to_json(&self) -> Result<Value> {
        self.check()?;
        serde_json::to_value(self).map_err(Error::other)
    }

    /// Reads the JSON of [`DurableRunRequest::to_json`].
    ///
    /// # Errors
    ///
    /// The JSON is no request.
    pub fn from_json(value: Value) -> Result<Self> {
        // The error of the reader can have a part of the request.
        let wire = Wire::deserialize(value).map_err(|_| invalid("RunRequest has a wrong form."))?;
        Self::try_from(wire)
    }
}

fn read_role(role: &str) -> Role {
    let role = role.trim().to_lowercase();
    if role.is_empty() {
        Role::USER
    } else {
        Role::from(role)
    }
}

/// A request as it is in JSON.
#[derive(Serialize, Deserialize)]
struct Wire {
    #[serde(default)]
    message: String,
    #[serde(default = "yes")]
    enable_tool_calls: bool,
    #[serde(default = "yes")]
    wait_for_response: bool,
    #[serde(default)]
    role: Option<String>,
    #[serde(default = "text")]
    request_response_format: String,
    #[serde(default, rename = "correlationId")]
    correlation_id: Option<String>,
    // Python takes each other type as no options.
    #[serde(default)]
    options: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    response_format: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    created_at: Option<Value>,
    #[serde(
        default,
        rename = "orchestrationId",
        skip_serializing_if = "Option::is_none"
    )]
    orchestration_id: Option<String>,
    #[serde(
        default,
        rename = "contextMessages",
        skip_serializing_if = "Option::is_none"
    )]
    context_messages: Option<Value>,
    #[serde(
        default,
        rename = "contextMessageIds",
        skip_serializing_if = "Option::is_none"
    )]
    context_message_ids: Option<Vec<String>>,
}

fn yes() -> bool {
    true
}

fn text() -> String {
    "text".to_owned()
}

impl Serialize for DurableRunRequest {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let messages = self.context_messages.clone();
        let wire = Wire {
            message: self.message.clone(),
            enable_tool_calls: self.enable_tool_calls,
            wait_for_response: self.wait_for_response,
            role: Some(self.role.to_string()),
            request_response_format: self.answer_as.clone(),
            correlation_id: Some(self.correlation_id.clone()),
            options: Value::Object(self.options.clone()),
            response_format: self.response_format.as_ref().map(format::write),
            created_at: self.created_at.map(|at| time::write(at).into()),
            orchestration_id: self.orchestration_id.clone().filter(|id| !id.is_empty()),
            context_messages: messages
                .map(|messages| messages.into_iter().map(Value::Object).collect()),
            context_message_ids: self.context_message_ids.clone(),
        };
        wire.serialize(serializer)
    }
}

impl TryFrom<Wire> for DurableRunRequest {
    type Error = Error;

    fn try_from(wire: Wire) -> Result<Self> {
        let id = wire.correlation_id.filter(|id| !id.is_empty());
        let id = id.ok_or_else(|| invalid("correlationId is required in RunRequest data"))?;
        let messages = match wire.context_messages {
            None => None,
            Some(Value::Array(items)) => Some(
                (items.into_iter())
                    .map(|item| match item {
                        Value::Object(message) => Ok(message),
                        _ => Err(invalid(NO_CONTEXT)),
                    })
                    .collect::<Result<Vec<_>>>()?,
            ),
            Some(_) => return Err(invalid(NO_CONTEXT)),
        };
        let request = Self {
            message: wire.message,
            correlation_id: id,
            role: read_role(wire.role.as_deref().unwrap_or_default()),
            answer_as: wire.request_response_format,
            response_format: wire.response_format.map(format::read).transpose()?,
            enable_tool_calls: wire.enable_tool_calls,
            wait_for_response: wire.wait_for_response,
            // The time is only a note. A wrong one is no reason to refuse the request.
            created_at: (wire.created_at.as_ref())
                .and_then(Value::as_str)
                .and_then(time::read),
            orchestration_id: wire.orchestration_id,
            options: match wire.options {
                Value::Object(options) => options,
                _ => JsonMap::new(),
            },
            context_messages: messages,
            context_message_ids: wire.context_message_ids,
        };
        request.check()?;
        Ok(request)
    }
}

impl fmt::Debug for DurableRunRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let context = self.context_messages.as_ref().map(Vec::len);
        f.debug_struct("DurableRunRequest")
            .field("correlation_id", &self.correlation_id)
            .field("role", &self.role)
            .field("message_bytes", &self.message.len())
            .field("context_messages", &context)
            .field("enable_tool_calls", &self.enable_tool_calls)
            .field("wait_for_response", &self.wait_for_response)
            .field("orchestration_id", &self.orchestration_id)
            .finish_non_exhaustive()
    }
}
