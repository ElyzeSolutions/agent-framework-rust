//! One message in the store. The names and the key are the ones of the Python version, so both can read the same history.

use agent_framework_core::{Session, stored_json};
use agent_framework_types::{Message, Result};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{Inner, wrong_answer};
use crate::Vector;
use crate::definition::{Definition, Field, FieldType, Metric};
use crate::providers::msgpack;

/// The form of the contents in the record. The message itself is always there as JSON too.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum ContentsFormat {
    /// JSON.
    #[default]
    Json,
    /// `MessagePack`, as a base64 text.
    MessagePack,
}

impl ContentsFormat {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::MessagePack => "msgpack",
        }
    }

    fn write(self, message: &Message) -> Result<String> {
        Ok(match self {
            Self::Json => serde_json::to_string(&message.contents)?,
            Self::MessagePack => {
                let contents = serde_json::to_value(&message.contents)?;
                BASE64_STANDARD.encode(msgpack::write(&contents))
            }
        })
    }
}

pub(super) fn definition(dimensions: Option<usize>) -> Result<Definition> {
    let indexed = [
        "application_id",
        "tenant_id",
        "agent_id",
        "source_id",
        "session_id",
    ];
    let mut fields = vec![Field::key("id", FieldType::Text)];
    fields.extend(indexed.map(|name| Field::data(name, FieldType::Text).indexed()));
    fields.extend(["created_at", "modified_at"].map(|name| Field::data(name, FieldType::Integer)));
    fields.extend(["message", "contents"].map(|name| Field::data(name, FieldType::Text)));
    if let Some(dimensions) = dimensions {
        fields.push(Field::vector("embedding", dimensions).metric(Metric::CosineSimilarity));
    }
    Definition::new(fields)
}

/// One message in the store.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct HistoryRecord {
    pub(super) id: String,
    application_id: String,
    tenant_id: String,
    agent_id: String,
    source_id: String,
    session_id: String,
    /// Nanoseconds since 1970. The order of the messages comes from it.
    pub(super) created_at: i64,
    pub(super) modified_at: i64,
    message: String,
    contents: String,
    #[serde(default)]
    pub(super) embedding: Option<Vector>,
}

impl HistoryRecord {
    /// The record of a message, without its times and its vector.
    ///
    /// `before` says how many messages before it in the same save have the same id. They are different messages, so each one gets a key
    /// of its own.
    pub(super) fn new(
        history: &Inner,
        session: &Session,
        message: &Message,
        before: usize,
    ) -> Result<Self> {
        // The key comes from the id of the message, so each message in the store needs one. An empty id says nothing.
        let mut message = message.clone();
        let id = message.message_id.take().filter(|id| !id.is_empty());
        let id = id.unwrap_or_else(|| Uuid::new_v4().to_string());
        message.message_id = Some(id.clone());
        let mut identity = vec![
            history.application.clone(),
            history.tenant.clone(),
            history.agent.clone(),
            history.id.clone(),
            session.id().to_owned(),
            id,
        ];
        if before > 0 {
            identity.push(before.to_string());
        }
        let identity = serde_json::to_string(&identity)?;
        Ok(Self {
            id: Uuid::new_v5(&Uuid::NAMESPACE_URL, identity.as_bytes()).to_string(),
            application_id: history.application.clone(),
            tenant_id: history.tenant.clone(),
            agent_id: history.agent.clone(),
            source_id: history.id.clone(),
            session_id: session.id().to_owned(),
            created_at: 0,
            modified_at: 0,
            message: stored_json(&message)?.to_string(),
            contents: history.format.write(&message)?,
            embedding: None,
        })
    }

    pub(super) fn to_message(&self) -> Result<Message> {
        serde_json::from_str(&self.message).map_err(|error| {
            wrong_answer("Vector history record has an invalid message payload.").with_source(error)
        })
    }
}
