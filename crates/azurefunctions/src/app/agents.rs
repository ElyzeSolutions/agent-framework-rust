//! One agent of the app.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::Agent;
use agent_framework_core::types::Result;
use agent_framework_durable::{AddressVersion, DurableAgent, Tasks};

use super::settings::Configure;
use super::{AppSettings, invalid};

/// The settings of one agent. `None` takes the setting of the app.
#[derive(Clone, Default)]
pub struct AgentOptions {
    /// The agent has the route `agents/{name}/run`.
    pub http_endpoint: Option<bool>,
    /// The agent is a tool of the MCP server of the app.
    pub mcp_tool: Option<bool>,
    /// The durable settings, in the place of [`AppSettings::configure`].
    pub configure: Option<Configure>,
}

impl fmt::Debug for AgentOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AgentOptions")
            .field("http_endpoint", &self.http_endpoint)
            .field("mcp_tool", &self.mcp_tool)
            .field("configure", &self.configure.is_some())
            .finish()
    }
}

/// An agent with the settings that it has in the app.
#[derive(Clone)]
pub(crate) struct HostedAgent {
    pub(crate) name: String,
    pub(crate) agent: Arc<dyn Agent>,
    pub(crate) http_endpoint: bool,
    pub(crate) mcp_tool: bool,
    configure: Option<Configure>,
}

impl HostedAgent {
    pub(super) fn new(
        agent: Arc<dyn Agent>,
        options: AgentOptions,
        app: &AppSettings,
    ) -> Result<Self> {
        let name = agent.info().name.as_deref().unwrap_or_default().to_owned();
        if name.trim().is_empty() {
            return Err(invalid("Agent does not have a 'name' attribute."));
        }
        // The name is a part of a route and of an address.
        if name.contains(['/', '\\', '?', '#', '{', '}', '@']) || name.chars().any(char::is_control)
        {
            return Err(invalid(
                "The name of an agent in an app must have none of the signs / \\ ? # { } @.",
            ));
        }
        // `v2-x` of the first generation has the address of `x` of the second one.
        if app.address_version == AddressVersion::V2 && name.to_lowercase().starts_with("v2-") {
            return Err(invalid(
                "The name of an agent must not start with 'v2-' in an app with addresses of the second generation.",
            ));
        }
        Ok(Self {
            name,
            agent,
            http_endpoint: options.http_endpoint.unwrap_or(app.http_endpoints),
            mcp_tool: options.mcp_tool.unwrap_or(app.mcp_tools),
            configure: options.configure.or_else(|| app.configure.clone()),
        })
    }

    /// Two agents with one name would write into the same conversations.
    pub(super) fn check_same(&self, new: &Self) -> Result<()> {
        let name = &new.name;
        if !Arc::ptr_eq(&self.agent, &new.agent) || self.name != *name {
            return Err(invalid(format!(
                "The app has another agent with the name '{name}': different registrations must not share a durable identity."
            )));
        }
        let same_code = match (&self.configure, &new.configure) {
            (None, None) => true,
            (Some(old), Some(new)) => Arc::ptr_eq(old, new),
            _ => false,
        };
        if !same_code || (self.http_endpoint, self.mcp_tool) != (new.http_endpoint, new.mcp_tool) {
            return Err(invalid(format!(
                "The agent '{name}' is in the app with different settings."
            )));
        }
        tracing::warn!(agent = %name, "the agent is in the app already");
        Ok(())
    }

    pub(super) fn register(&self, app: &AppSettings, tasks: &mut Tasks) -> Result<()> {
        let agent = DurableAgent::new(Arc::clone(&self.agent))?;
        let agent = match &self.configure {
            Some(configure) => configure(agent),
            None => agent,
        };
        // This makes the entity of the older addresses, too, when the program wants it.
        agent.with_version(app.address_version).register(tasks)
    }

    /// The text for the user of the tool.
    pub(crate) fn description(&self) -> String {
        let text = self.agent.info().description.as_deref();
        let text = text.filter(|text| !text.trim().is_empty());
        text.map_or_else(
            || format!("Interact with {} agent", self.name),
            str::to_owned,
        )
    }
}
