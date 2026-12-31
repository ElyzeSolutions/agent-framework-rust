//! The settings of an app.

use std::fmt;
use std::sync::Arc;

use agent_framework_durable::{AddressVersion, DurableAgent, Polling};

use crate::AuthLevel;

/// Changes the durable settings of an agent, for example its journal or the time that its conversations stay.
pub type Configure = Arc<dyn Fn(DurableAgent) -> DurableAgent + Send + Sync>;

/// The settings of an app. Those about functions are for each agent that has no own setting.
#[derive(Clone)]
pub struct AppSettings {
    /// The key that a caller of the HTTP functions needs.
    pub auth_level: AuthLevel,
    /// The app has the function `health`. It shows the names of the agents.
    pub health_check: bool,
    /// Each agent has the route `agents/{name}/run`.
    pub http_endpoints: bool,
    /// Each agent is a tool of the MCP server of the app. The host then needs a storage account in `AzureWebJobsStorage`, also on the
    /// machine of a developer.
    pub mcp_tools: bool,
    /// How long a caller waits for an answer, and how often the app looks for it. The host and the network in front of it end a request
    /// after some minutes, so a long time is no help.
    pub polling: Polling,
    /// The largest body of a request to an agent, in bytes. Default: 1 MiB.
    pub body_limit: usize,
    /// The generation of the addresses of new conversations.
    ///
    /// An app with the second one goes on with the conversations of an older program only when [`configure`](Self::configure) says so:
    /// [`DurableAgent::with_old_sessions`]. Until then the older program must do the work for them.
    pub address_version: AddressVersion,
    /// The durable settings of all agents. Without it they are the ones of [`DurableAgent::new`]: without a journal, and conversations
    /// stay until somebody deletes them.
    pub configure: Option<Configure>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            auth_level: AuthLevel::default(),
            health_check: true,
            http_endpoints: true,
            mcp_tools: false,
            polling: Polling::default(),
            body_limit: 1 << 20,
            address_version: AddressVersion::default(),
            configure: None,
        }
    }
}

impl fmt::Debug for AppSettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AppSettings")
            .field("auth_level", &self.auth_level)
            .field("health_check", &self.health_check)
            .field("http_endpoints", &self.http_endpoints)
            .field("mcp_tools", &self.mcp_tools)
            .field("polling", &self.polling)
            .field("body_limit", &self.body_limit)
            .field("address_version", &self.address_version)
            .field("configure", &self.configure.is_some())
            .finish()
    }
}
