//! The settings of an app.

use std::fmt;
use std::sync::Arc;

use agent_framework_durable::{AddressVersion, DurableAgent, Polling};
use agent_framework_hosting::web::OwnerRule;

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
    /// Each agent has the route `agents/{name}/run`. The routes of a workflow are always there.
    pub http_endpoints: bool,
    /// Each agent is a tool of the MCP server of the app. A workflow is one only with
    /// [`WorkflowOptions::mcp_tool`](crate::WorkflowOptions::mcp_tool). The host then needs a storage account in `AzureWebJobsStorage`, also on the
    /// machine of a developer.
    pub mcp_tools: bool,
    /// How long a caller waits for an answer, and how often the app looks for it. The host and the network in front of it end a request
    /// after some minutes, so a long time is no help.
    pub polling: Polling,
    /// The largest body of a request, in bytes. Default: 1 MiB.
    pub body_limit: usize,
    /// The generation of the addresses of new conversations.
    ///
    /// An app with the second one goes on with the conversations of an older program only when [`configure`](Self::configure) says so:
    /// [`DurableAgent::with_old_sessions`]. Until then the older program must do the work for them.
    pub address_version: AddressVersion,
    /// Who asks. The rule reads the headers that a sign-in in front of the app wrote, over HTTP and for tools. Only the sign-in may write
    /// them: it must take them out of a request of a caller.
    ///
    /// With a rule, a conversation belongs to the caller that started it. The same id of another caller is another conversation, and a
    /// caller without an owner gets the status 401. Conversations from the time without a rule do not go on. Without a rule, the key of
    /// the function is the only check.
    ///
    /// The same holds for the runs of a workflow: only the caller that started a run sees its status and answers its questions. Every
    /// other caller gets the answer for a run that does not exist.
    pub owner: Option<OwnerRule>,
    /// The durable settings of all agents. Without it they are the ones of [`DurableAgent::new`]: without a journal, and conversations
    /// stay until somebody deletes them.
    pub configure: Option<Configure>,
    /// The durable settings of the agents inside of workflows. Without it they are the ones of [`configure`](Self::configure).
    pub workflow_agents: Option<Configure>,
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
            owner: None,
            configure: None,
            workflow_agents: None,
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
            .field("owner", &self.owner.is_some())
            .field("configure", &self.configure.is_some())
            .field("workflow_agents", &self.workflow_agents.is_some())
            .finish()
    }
}
