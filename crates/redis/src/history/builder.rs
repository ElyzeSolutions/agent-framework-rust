//! The settings of a history.

use agent_framework_types::Result;
use tracing::warn;

use super::RedisHistory;
use super::key::{Keys, Scope};
use crate::RedisConnection;
use crate::error::wrong;

/// Collects the settings of a [`RedisHistory`].
#[must_use]
pub struct RedisHistoryBuilder {
    connection: RedisConnection,
    source_id: String,
    key_prefix: String,
    tenant_id: Option<String>,
    application_id: Option<String>,
    agent_id: Option<String>,
    has_plain_keys: bool,
    max_messages: Option<usize>,
    max_loaded: Option<usize>,
}

impl RedisHistoryBuilder {
    pub(super) fn new(connection: RedisConnection) -> Self {
        Self {
            connection,
            source_id: "redis_memory".to_owned(),
            key_prefix: "chat_messages".to_owned(),
            tenant_id: None,
            application_id: None,
            agent_id: None,
            has_plain_keys: false,
            max_messages: None,
            max_loaded: None,
        }
    }

    /// The name of the store in an agent. It is a part of each key. Without it: `redis_memory`.
    pub fn source_id(mut self, id: impl Into<String>) -> Self {
        self.source_id = id.into();
        self
    }

    /// The first part of each key. Without it: `chat_messages`.
    pub fn key_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.key_prefix = prefix.into();
        self
    }

    /// The tenant. Another tenant does not find its sessions, also not with the same session id.
    pub fn tenant_id(mut self, id: impl Into<String>) -> Self {
        self.tenant_id = Some(id.into());
        self
    }

    /// The application. It is necessary, so that two applications on one server do not read each other's messages.
    pub fn application_id(mut self, id: impl Into<String>) -> Self {
        self.application_id = Some(id.into());
        self
    }

    /// The agent, when each agent has its own conversations.
    pub fn agent_id(mut self, id: impl Into<String>) -> Self {
        self.agent_id = Some(id.into());
        self
    }

    /// Uses the old keys `<prefix>:<session id>`, to read what an old version of the Python package wrote.
    ///
    /// Applications and tenants are not apart then, and a prefix or a session id with `:` can name the list of another session. Move the
    /// messages to the new keys.
    pub fn plain_keys(mut self) -> Self {
        self.has_plain_keys = true;
        self
    }

    /// The most messages of a session that stay in the server. The oldest ones go away. A call always goes together with its result, and
    /// a request for an approval stays until somebody has answered it.
    ///
    /// With 0 nothing is written. What is stored already stays; [`RedisHistory::clear`] removes it.
    pub fn max_messages(mut self, count: usize) -> Self {
        self.max_messages = Some(count);
        self
    }

    /// Loads only the newest messages. The server keeps the others.
    pub fn max_loaded(mut self, count: usize) -> Self {
        self.max_loaded = Some(count);
        self
    }

    /// Makes the history. It sends nothing.
    ///
    /// # Errors
    ///
    /// The application is missing, an id is empty, or the old keys are used together with an id that they cannot hold.
    pub fn build(self) -> Result<RedisHistory> {
        let keys = if self.has_plain_keys {
            if self.tenant_id.is_some() || self.application_id.is_some() || self.agent_id.is_some()
            {
                return wrong(
                    "The plain keys cannot hold a tenant_id, application_id or agent_id.",
                );
            }
            warn!(
                "A history in Redis uses the old plain keys. They do not keep applications apart."
            );
            Keys::Plain(self.key_prefix)
        } else {
            let application = self.application_id.as_deref();
            let Some(application) = application.filter(|id| !id.is_empty()) else {
                return wrong("A history in Redis needs an application_id that is not empty.");
            };
            for (name, id) in [("tenant_id", &self.tenant_id), ("agent_id", &self.agent_id)] {
                if id.as_deref() == Some("") {
                    return wrong(format!("The {name} of a history in Redis is empty."));
                }
            }
            Keys::scoped(&Scope {
                prefix: &self.key_prefix,
                tenant: self.tenant_id.as_deref(),
                application,
                agent: self.agent_id.as_deref(),
                source: &self.source_id,
            })
        };
        Ok(RedisHistory {
            source_id: self.source_id,
            connection: self.connection,
            keys,
            max_messages: self.max_messages,
            max_loaded: self.max_loaded,
        })
    }
}
