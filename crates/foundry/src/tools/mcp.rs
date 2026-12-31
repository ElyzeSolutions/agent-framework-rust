//! An MCP server that Foundry calls.

use std::collections::BTreeMap;
use std::fmt;

use agent_framework_core::types::{Error, JsonMap, Result, ShownUri};
use agent_framework_core::{Tool, ToolRunner};
use agent_framework_openai::request::HostedMcpServer as PlainServer;

use super::{Fields, McpApproval};
use crate::project::wrong;

/// Foundry calls the tools of an MCP server. It needs an address or a connection of the project.
#[derive(Clone, Default)]
pub struct HostedMcpServer {
    /// The name of the server. The service gets it with `_` in the place of each space.
    pub name: String,
    /// The address of the server.
    pub url: Option<String>,
    /// The connection of the project with the address and the login of the server.
    pub project_connection_id: Option<String>,
    /// What the server is for.
    pub description: Option<String>,
    /// Whether a person must agree before a call. `None` is the default of the service.
    pub approval: Option<McpApproval>,
    /// The tools that the model may use. An empty list allows none; `None` allows all.
    pub allowed_tools: Option<Vec<String>>,
    /// Headers for the server. They can hold a secret. With a connection they are not sent, because the connection has the login.
    pub headers: BTreeMap<String, String>,
    /// More settings.
    pub more: JsonMap,
}

/// The values of the headers and the query of the address are not shown.
impl fmt::Debug for HostedMcpServer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HostedMcpServer")
            .field("name", &self.name)
            .field("url", &self.url.as_deref().map(ShownUri))
            .field("project_connection_id", &self.project_connection_id)
            .field("description", &self.description)
            .field("approval", &self.approval)
            .field("allowed_tools", &self.allowed_tools)
            .field("headers", &self.headers.keys())
            .field("more", &self.more.keys())
            .finish()
    }
}

/// Fails without an address and without a connection.
impl TryFrom<HostedMcpServer> for Tool {
    type Error = Error;

    fn try_from(server: HostedMcpServer) -> Result<Self> {
        let filled = |text: Option<String>| text.filter(|text| !text.is_empty());
        let url = filled(server.url);
        let connection = filled(server.project_connection_id);
        if url.is_none() && connection.is_none() {
            return Err(wrong(
                "MCP tool requires either 'url' or 'project_connection_id' to be specified.",
            ));
        }
        let mut headers = server.headers;
        if connection.is_some() && !headers.is_empty() {
            tracing::warn!(
                "the headers of the MCP server '{}' are not sent, because its project connection has the login",
                server.name
            );
            headers.clear();
        }
        let plain = Self::from(PlainServer {
            name: server.name,
            url: url.unwrap_or_default(),
            description: server.description,
            approval: server.approval,
            allowed_tools: server.allowed_tools,
            headers,
            ..PlainServer::default()
        });
        let mut all = server.more;
        if let ToolRunner::Service(own) = plain.runner() {
            all.extend(own.iter().map(|(key, value)| (key.clone(), value.clone())));
        }
        Ok(Fields::new(all)
            .maybe("project_connection_id", connection)
            .tool("mcp"))
    }
}
