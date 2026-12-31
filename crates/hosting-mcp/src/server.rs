//! A server with agents as tools.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;

use agent_framework_core::StopToken;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_hosting::Owner;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, ErrorCode, ErrorData, Implementation, ListToolsResult,
    PaginatedRequestParams, ServerCapabilities, ServerConfig,
};
use rmcp::service::RequestContext;
use rmcp::{RoleServer, ServerHandler};

use crate::AgentMcpTool;

type Rule = dyn Fn(&RequestContext<RoleServer>) -> Option<Owner> + Send + Sync;

/// How a server finds the owner of a call. Each server needs one: there is no default that lets people share their conversations.
///
/// Over HTTP the extensions of the context have the head of the request. [`router`](AgentMcpServer::router) makes this rule from the
/// usual one. A server that talks to one person, for example over standard input and output, gives always the same owner.
#[derive(Clone)]
pub struct McpOwnerRule(Arc<Rule>);

impl fmt::Debug for McpOwnerRule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("McpOwnerRule")
    }
}

impl McpOwnerRule {
    /// A rule. A call without an owner is refused.
    pub fn new(
        rule: impl Fn(&RequestContext<RoleServer>) -> Option<Owner> + Send + Sync + 'static,
    ) -> Self {
        Self(Arc::new(rule))
    }
}

/// A server of the protocol with agents as tools. A clone is the same server.
///
/// It is a [`ServerHandler`], so it works with each transport of [`rmcp`]. When the caller takes back a call or goes away, the run of
/// the agent stops.
#[derive(Debug, Clone)]
pub struct AgentMcpServer {
    tools: Arc<[AgentMcpTool]>,
    pub(crate) owners: McpOwnerRule,
    about: Implementation,
}

impl AgentMcpServer {
    /// A server with these tools.
    ///
    /// # Errors
    ///
    /// Two tools have the same name.
    pub fn new(
        tools: impl IntoIterator<Item = AgentMcpTool>,
        owners: McpOwnerRule,
    ) -> Result<Self> {
        let tools: Arc<[AgentMcpTool]> = tools.into_iter().collect();
        let mut names = BTreeSet::new();
        if let Some(tool) = tools.iter().find(|tool| !names.insert(tool.name())) {
            let text = format!("two MCP tools have the name '{}'", tool.name());
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        let about = Implementation::new("agent-framework-rust", env!("CARGO_PKG_VERSION"));
        Ok(Self {
            tools,
            owners,
            about,
        })
    }

    /// What the server says about itself: its name and the version of the program.
    #[must_use]
    pub fn about(mut self, name: impl Into<String>, version: impl Into<String>) -> Self {
        self.about = Implementation::new(name, version);
        self
    }

    /// The tools.
    #[must_use]
    pub fn tools(&self) -> &[AgentMcpTool] {
        &self.tools
    }

    fn owner(&self, context: &RequestContext<RoleServer>) -> Result<Owner, ErrorData> {
        (self.owners.0)(context).ok_or_else(|| {
            let text = "The request needs a sign-in.";
            ErrorData::new(ErrorCode::INVALID_REQUEST, text, None)
        })
    }
}

impl ServerHandler for AgentMcpServer {
    fn get_info(&self) -> ServerConfig {
        let can = ServerCapabilities::builder().enable_tools().build();
        ServerConfig::new(can).with_server_info(self.about.clone())
    }

    async fn list_tools(
        &self,
        request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        self.owner(&context)?;
        if request.is_some_and(|request| request.cursor.is_some()) {
            return Err(ErrorData::invalid_params("Unknown cursor.", None));
        }
        let mut tools = Vec::with_capacity(self.tools.len());
        for tool in self.tools.iter() {
            tools.push(tool.definition().await.map_err(|error| {
                // The answer to a list has no field for an error, so the caller gets one of the protocol.
                match crate::error::failed(tool.name(), &error) {
                    Err(own) => own,
                    Ok(_) => ErrorData::internal_error("The tools cannot be listed now.", None),
                }
            })?);
        }
        Ok(ListToolsResult::with_all_items(tools))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let owner = self.owner(&context)?;
        let named = |tool: &&AgentMcpTool| tool.name() == request.name;
        let Some(tool) = self.tools.iter().find(named) else {
            let text = format!("Unknown MCP tool: {}", request.name);
            return Err(ErrorData::invalid_params(text, None));
        };
        let stop = StopToken::new();
        let end = tool.call_tool(&owner, &request.name, request.arguments, &stop);
        tokio::select! {
            biased;
            end = end => end.map(Into::into),
            // Nobody reads this answer. The call is dropped, which stops the run.
            () = context.ct.cancelled() => {
                Err(ErrorData::internal_error("The call was cancelled.", None))
            }
        }
    }
}
