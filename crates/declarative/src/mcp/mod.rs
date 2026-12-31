//! Tools of MCP servers in a workflow. The definition names a server and a tool, and a handler of the program decides whether and how
//! the call goes out.

#[cfg(feature = "mcp")]
mod handler;

use std::collections::BTreeSet;
use std::fmt;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Content, JsonMap, Result};

use crate::http::without_secrets;

#[cfg(feature = "mcp")]
pub use handler::DefaultMcpToolHandler;

/// One call of a tool of an MCP server.
///
/// `Debug` shows no value of a header and no argument: each can hold a secret.
#[derive(Clone, Default, PartialEq)]
pub struct McpToolInvocation {
    /// The address of the server.
    pub server_url: String,
    /// The name of the tool on the server.
    pub tool_name: String,
    /// A name of the server for people.
    pub server_label: Option<String>,
    /// The arguments of the tool.
    pub arguments: JsonMap,
    /// The headers in the order of the definition.
    pub headers: Vec<(String, String)>,
    /// The name of a connection of the program, for example to choose credentials.
    pub connection_name: Option<String>,
    /// A person saw this server, this tool and these arguments, and said yes. So all arguments must go out as they are, but for the ones
    /// that [`McpToolHandler::forced_arguments`] names.
    pub is_approved: bool,
}

impl McpToolInvocation {
    /// A call without arguments and without headers.
    pub fn new(server_url: impl Into<String>, tool_name: impl Into<String>) -> Self {
        Self {
            server_url: server_url.into(),
            tool_name: tool_name.into(),
            ..Self::default()
        }
    }
}

impl fmt::Debug for McpToolInvocation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let headers: Vec<_> = self.headers.iter().map(|(name, _)| name).collect();
        f.debug_struct("McpToolInvocation")
            .field("server_url", &without_secrets(&self.server_url))
            .field("tool_name", &self.tool_name)
            .field("server_label", &self.server_label)
            .field("arguments", &self.arguments.keys())
            .field("headers", &headers)
            .field("connection_name", &self.connection_name)
            .field("is_approved", &self.is_approved)
            .finish()
    }
}

/// What a call gave.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct McpToolResult {
    /// The parts of the result.
    pub outputs: Vec<Content>,
    /// The tool failed, and this is what it said. The workflow goes on with this text as the result.
    pub error: Option<String>,
}

impl McpToolResult {
    /// The result of a tool that worked.
    #[must_use]
    pub fn new(outputs: Vec<Content>) -> Self {
        Self {
            outputs,
            error: None,
        }
    }

    /// The result of a tool that failed.
    pub fn failed(error: impl Into<String>) -> Self {
        let error = error.into();
        Self {
            outputs: vec![Content::text(format!("Error: {error}"))],
            error: Some(error),
        }
    }
}

/// Runs the calls of the action `InvokeMcpTool`. Without a handler no workflow can have this action.
///
/// The address, the headers and the arguments come from a definition, and a formula can put data from outside into them. So a handler
/// must decide which servers it allows. `DefaultMcpToolHandler` does it with a list.
pub trait McpToolHandler: Send + Sync {
    /// Runs one call. When the caller drops the future, the call must stop.
    ///
    /// # Errors
    ///
    /// The server did not answer. It ends the run of the workflow. A tool that failed is no error here, see [`McpToolResult::failed`].
    fn invoke_tool(&self, invocation: McpToolInvocation) -> BoxFuture<'_, Result<McpToolResult>>;

    /// The names of the arguments that the program sets for this call, whatever the definition writes. The question to a person names
    /// them. The workflow asks before it starts the call, so this must not go to the server.
    ///
    /// `None`: not known. Then the question says that the program can change the arguments. This is the default.
    ///
    /// # Errors
    ///
    /// The handler cannot say it now. It ends the run of the workflow, and nobody is asked.
    fn forced_arguments(
        &self,
        invocation: McpToolInvocation,
    ) -> BoxFuture<'_, Result<Option<BTreeSet<String>>>> {
        drop(invocation);
        Box::pin(async { Ok(None) })
    }
}

#[deny(clippy::missing_trait_methods)]
impl<H: McpToolHandler + ?Sized> McpToolHandler for std::sync::Arc<H> {
    fn invoke_tool(&self, invocation: McpToolInvocation) -> BoxFuture<'_, Result<McpToolResult>> {
        (**self).invoke_tool(invocation)
    }

    fn forced_arguments(
        &self,
        invocation: McpToolInvocation,
    ) -> BoxFuture<'_, Result<Option<BTreeSet<String>>>> {
        (**self).forced_arguments(invocation)
    }
}
