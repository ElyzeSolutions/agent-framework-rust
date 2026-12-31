//! The settings of an agent.

use agent_framework_core::AgentInfo;
use agent_framework_core::types::{Error, ErrorKind, Result};
use std::sync::Arc;
use uuid::Uuid;

#[cfg(feature = "reqwest")]
mod connect;

use crate::agent::Parts;
use crate::{CopilotClient, CopilotStudioAgent};

/// Makes a [`CopilotStudioAgent`]. It needs a [`client`](Self::client), or the place of the agent and a token.
#[derive(Default)]
#[must_use = "a builder makes nothing before `build`"]
pub struct CopilotStudioAgentBuilder {
    id: Option<String>,
    name: Option<String>,
    description: Option<String>,
    client: Option<CopilotClient>,
    #[cfg(feature = "reqwest")]
    connect: connect::Connect,
}

impl CopilotStudioAgentBuilder {
    /// The id of the agent in this program. Without one it gets a new one.
    pub fn id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// The name.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// What the agent is for.
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// A client of the program. Then the settings of the connection do not count.
    pub fn client(mut self, client: CopilotClient) -> Self {
        self.client = Some(client);
        self
    }

    /// Makes the agent. Nothing is sent yet.
    ///
    /// # Errors
    ///
    /// There is no client, and a setting of the connection is missing or cannot stand in an address.
    pub fn build(self) -> Result<CopilotStudioAgent> {
        #[cfg(feature = "reqwest")]
        let client = match self.client {
            Some(client) => client,
            None => self.connect.open()?,
        };
        #[cfg(not(feature = "reqwest"))]
        let client = self
            .client
            .ok_or_else(|| missing("A client is required."))?;
        let id = self.id.unwrap_or_else(|| Uuid::new_v4().to_string());
        Ok(CopilotStudioAgent(Arc::new(Parts {
            info: AgentInfo {
                id: id.into(),
                name: self.name.map(Into::into),
                description: self.description.map(Into::into),
            },
            client,
        })))
    }
}

fn missing(text: &str) -> Error {
    Error::new(ErrorKind::SettingNotFound, text)
}
