//! One entry of the conversation: a request, an answer or a compaction.

use std::fmt;

use agent_framework_core::types::{
    AgentResponse, ErrorKind, JsonMap, Message, Result, UsageDetails,
};
use serde::Deserialize;
use serde_json::Value;

use super::data;
use super::shared::{Owner, messages_to_core, usage_to_core};
use super::stored::StoredMessage;
use crate::{invalid, time};

/// What an entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum EntryKind {
    /// What the caller sent.
    Request,
    /// What the agent answered.
    Response,
    /// A failed turn.
    Error,
    /// A summary in the place of older messages.
    Compaction,
    /// A kind that this program does not know. It stays in the state.
    Unknown,
}

/// One entry of the conversation. `Debug` shows no text.
#[derive(Clone, Copy, PartialEq)]
pub struct Entry<'a>(&'a JsonMap);

pub(super) fn entries(state: &JsonMap) -> impl DoubleEndedIterator<Item = Entry<'_>> {
    let history = data(state)
        .get("conversationHistory")
        .and_then(Value::as_array);
    (history.into_iter().flatten())
        .filter_map(Value::as_object)
        .map(Entry)
}

impl<'a> Entry<'a> {
    /// What this entry is. A response with an error that is not from a tool is an [`EntryKind::Error`], too.
    #[must_use]
    pub fn kind(&self) -> EntryKind {
        match self.0.get("$type").and_then(Value::as_str) {
            Some("request") => EntryKind::Request,
            Some("response") if self.has_error() => EntryKind::Error,
            Some("response") => EntryKind::Response,
            Some("errorResponse") => EntryKind::Error,
            Some("compaction") => EntryKind::Compaction,
            _ => EntryKind::Unknown,
        }
    }

    fn has_error(self) -> bool {
        let status = self
            .0
            .get("extensionData")
            .and_then(|data| data.get("durable_status"));
        status.is_some_and(|status| status == "error") || has_error_content(self.0)
    }

    /// The saved JSON of the entry.
    #[must_use]
    pub fn json(&self) -> &'a JsonMap {
        self.0
    }

    /// The id of the turn.
    #[must_use]
    pub fn correlation_id(&self) -> Option<&'a str> {
        self.text("correlationId")
    }

    /// The orchestration that asked.
    #[must_use]
    pub fn orchestration_id(&self) -> Option<&'a str> {
        self.text("orchestrationId")
    }

    /// When the entry was made, as it was written.
    #[must_use]
    pub fn created_at(&self) -> Option<&'a str> {
        self.text("createdAt")
    }

    fn text(self, name: &str) -> Option<&'a str> {
        self.0.get(name).and_then(Value::as_str)
    }

    /// The messages as they are saved.
    pub fn stored_messages(&self) -> impl DoubleEndedIterator<Item = StoredMessage<'a>> + use<'a> {
        let messages = self.0.get("messages").and_then(Value::as_array);
        (messages.into_iter().flatten())
            .filter_map(Value::as_object)
            .map(StoredMessage::new)
    }

    /// The messages.
    ///
    /// # Errors
    ///
    /// A message has no form that this program can read.
    pub fn messages(&self) -> Result<Vec<Message>> {
        messages_to_core(self.0, Owner::Entry)
    }

    /// The token counts of an answer.
    ///
    /// # Errors
    ///
    /// A count is not valid.
    pub fn usage(&self) -> Result<Option<UsageDetails>> {
        let Some(usage) = self.0.get("usage").and_then(Value::as_object) else {
            return Ok(None);
        };
        // An old program wrote null for a count that nobody measured.
        let known = usage
            .iter()
            .filter(|(key, value)| !(key.ends_with("TokenCount") && value.is_null()));
        let known: JsonMap = known
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let usage = UsageDetails::deserialize(usage_to_core(&known.into())?);
        usage.map(Some).map_err(|error| {
            agent_framework_core::types::Error::new(
                ErrorKind::InvalidValue,
                "The token counts of an entry are not valid.",
            )
            .with_source(error)
        })
    }

    /// The entry as an answer.
    ///
    /// # Errors
    ///
    /// The entry is a request, or this program cannot read it.
    pub fn response(&self) -> Result<AgentResponse> {
        let kind = self.kind();
        if !matches!(kind, EntryKind::Response | EntryKind::Error) {
            return Err(invalid("This entry of the conversation is not an answer."));
        }
        let properties = self.0.get("extensionData").and_then(Value::as_object);
        let mut properties = properties.cloned().unwrap_or_default();
        if self.text("$type") == Some("errorResponse") {
            properties.insert("durable_status".to_owned(), "error".into());
        }
        Ok(AgentResponse {
            messages: self.messages()?,
            usage_details: self.usage()?,
            // A text that is no time can be anything, and it must not reach the caller.
            created_at: (self.created_at())
                .filter(|text| time::read(text).is_some())
                .map(str::to_owned),
            additional_properties: properties,
            ..AgentResponse::default()
        })
    }
}

/// True when an answer in the shared form has an error that is not from a tool.
pub(super) fn has_error_content(owner: &JsonMap) -> bool {
    let messages = owner.get("messages").and_then(Value::as_array);
    (messages.into_iter().flatten())
        .filter(|message| message.get("role").is_none_or(|role| role != "tool"))
        .filter_map(|message| message.get("contents").and_then(Value::as_array))
        .flatten()
        .any(|content| content.get("$type").is_some_and(|kind| kind == "error"))
}

impl fmt::Debug for Entry<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let messages = self.0.get("messages").and_then(Value::as_array);
        f.debug_struct("Entry")
            .field("kind", &self.kind())
            .field("messages", &messages.map_or(0, Vec::len))
            .finish_non_exhaustive()
    }
}
