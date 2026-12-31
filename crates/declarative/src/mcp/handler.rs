//! The ready handler for the MCP tools of a workflow.

use std::collections::BTreeSet;
use std::fmt;
use std::num::NonZeroUsize;
use std::time::Duration;

use agent_framework_core::types::{Content, Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{BoxFuture, Values};
use agent_framework_mcp::{ExtraArguments, McpServer, McpServerBuilder};
use http::{HeaderMap, HeaderName, HeaderValue};
use serde_json::Value;

use super::{McpToolHandler, McpToolInvocation, McpToolResult};
use crate::http::{Allowed, check_headers};

/// The name of the operation that gives the list of tools.
const LIST_TOOLS: &str = "tools/list";

/// How long a server can need to end its session.
const CLOSING: Duration = Duration::from_secs(5);

type Choose =
    dyn Fn(McpToolInvocation) -> BoxFuture<'static, Result<Option<McpServerBuilder>>> + Send + Sync;

/// Calls the MCP tools of a workflow on the servers that the program allows.
///
/// Each call has a session of its own, and it ends before the workflow goes on. So two runs never share one. The tool `tools/list`
/// gives the list of the tools of the server as a JSON text.
///
/// The connection to a server needs the feature `http`, which is on by default. Without it, give the handler its servers with
/// [`choose_server`](Self::choose_server).
///
/// ```
/// use agent_framework_declarative::{DefaultMcpToolHandler, WorkflowFactory};
///
/// # fn main() -> agent_framework_core::types::Result<()> {
/// let mcp = DefaultMcpToolHandler::to(["https://mcp.example.com"])?;
/// let factory = WorkflowFactory::new().mcp_tool_handler(mcp);
/// # Ok(())
/// # }
/// ```
pub struct DefaultMcpToolHandler {
    allowed: Allowed,
    choose: Option<Box<Choose>>,
    max_pages: Option<usize>,
    max_items: Option<usize>,
    /// None: the limit of the server.
    max_bytes: Option<NonZeroUsize>,
}

impl DefaultMcpToolHandler {
    /// Calls only these servers. Each one is a scheme, a host and a port when it is not the usual one, for example
    /// `https://mcp.example.com`.
    ///
    /// # Errors
    ///
    /// An address is no absolute HTTP or HTTPS URL, or it has more than a server in it.
    pub fn to<S: AsRef<str>>(servers: impl IntoIterator<Item = S>) -> Result<Self> {
        Ok(Self::with(Allowed::only(servers)?))
    }

    /// Calls each server that a definition names, also in the own network of the program. Use it only when you wrote the definitions,
    /// and when no formula puts data from outside into an address.
    #[must_use]
    pub fn to_any_server() -> Self {
        Self::with(Allowed::any())
    }

    fn with(allowed: Allowed) -> Self {
        Self {
            allowed,
            choose: None,
            max_pages: Some(100),
            max_items: Some(1000),
            max_bytes: None,
        }
    }

    /// Makes the server for each call, for example with credentials for the name of the connection. The handler sets the limits of the
    /// list and which arguments can go out, and the headers of the definition when it has some. With `None` the handler makes the
    /// server itself.
    ///
    /// For an argument that only the program may give, for example a tenant, use [`McpServerBuilder::force_value`]. The values of the run
    /// do not come here. A call that needs an approval comes here two times: before the question, for the names of these arguments, and
    /// after the yes. So it must not start anything.
    #[must_use]
    pub fn choose_server<F, B>(mut self, choose: F) -> Self
    where
        F: Fn(McpToolInvocation) -> B + Send + Sync + 'static,
        B: Future<Output = Result<Option<McpServerBuilder>>> + Send + 'static,
    {
        self.choose = Some(Box::new(move |invocation| Box::pin(choose(invocation))));
        self
    }

    /// The most pages of the list of tools. The default is 100. `None` is no limit, only for servers that you trust.
    #[must_use]
    pub fn max_discovery_pages(mut self, limit: impl Into<Option<usize>>) -> Self {
        self.max_pages = limit.into();
        self
    }

    /// The most tools of a server. The default is 1000. `None` is no limit, only for servers that you trust.
    #[must_use]
    pub fn max_discovery_items(mut self, limit: impl Into<Option<usize>>) -> Self {
        self.max_items = limit.into();
        self
    }

    /// The most bytes of one answer of a server. The default is the one of [`McpServer`].
    #[must_use]
    pub const fn max_response_bytes(mut self, limit: NonZeroUsize) -> Self {
        self.max_bytes = Some(limit);
        self
    }

    async fn server_for(&self, invocation: &McpToolInvocation) -> Result<McpServer> {
        let url = self.allowed.check(&invocation.server_url)?;
        let headers = headers(&invocation.headers)?;
        let chosen = match &self.choose {
            Some(choose) => choose(invocation.clone()).await?,
            None => None,
        };
        let mut server = chosen.unwrap_or_else(|| {
            let label = invocation.server_label.as_deref();
            McpServer::http(label.unwrap_or("McpClient"), url.as_str())
        });
        if !headers.is_empty() {
            server = server.headers(headers);
        }
        if invocation.is_approved {
            // Else the server would run something other than what the person saw, when its schema changed since.
            let names = invocation.arguments.keys();
            server = server.extra_arguments(ExtraArguments::new().for_all(names));
        }
        if let Some(limit) = self.max_bytes {
            server = server.max_response_bytes(limit);
        }
        server
            .load_prompts(false)
            .max_discovery_pages(self.max_pages)
            .max_discovery_items(self.max_items)
            .build()
    }

    /// The names of the arguments that the server of the program sets.
    async fn forced(&self, invocation: McpToolInvocation) -> Result<Option<BTreeSet<String>>> {
        self.allowed.check(&invocation.server_url)?;
        headers(&invocation.headers)?;
        let server = match &self.choose {
            Some(choose) => choose(invocation).await?,
            None => None,
        };
        let names = |server: McpServerBuilder| server.forced_values().map(str::to_owned).collect();
        Ok(Some(server.map_or_default(names)))
    }

    async fn invoke(&self, invocation: McpToolInvocation) -> Result<McpToolResult> {
        let is_list = invocation.tool_name == LIST_TOOLS;
        if is_list && !invocation.arguments.is_empty() {
            let text = format!(
                "The reserved MCP '{LIST_TOOLS}' operation does not accept tool arguments."
            );
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        let session = Session(Some(self.server_for(&invocation).await?));
        let result = match &session.0 {
            Some(server) if is_list => catalog(server).await,
            Some(server) => call(server, invocation).await,
            None => Ok(McpToolResult::default()),
        };
        session.close().await;
        result
    }
}

impl McpToolHandler for DefaultMcpToolHandler {
    fn invoke_tool(&self, invocation: McpToolInvocation) -> BoxFuture<'_, Result<McpToolResult>> {
        Box::pin(self.invoke(invocation))
    }

    fn forced_arguments(
        &self,
        invocation: McpToolInvocation,
    ) -> BoxFuture<'_, Result<Option<BTreeSet<String>>>> {
        Box::pin(self.forced(invocation))
    }
}

impl fmt::Debug for DefaultMcpToolHandler {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DefaultMcpToolHandler")
            .field("allowed", &self.allowed)
            .field("max_discovery_pages", &self.max_pages)
            .field("max_discovery_items", &self.max_items)
            .field("max_response_bytes", &self.max_bytes)
            .finish_non_exhaustive()
    }
}

/// The server of one call. It ends also when the call is dropped in the middle.
struct Session(Option<McpServer>);

impl Session {
    async fn close(mut self) {
        if let Some(server) = self.0.take() {
            // The task ends the session also when nobody waits for it any more.
            let closing = tokio::spawn(close(server));
            if closing.await.is_err() {
                tracing::warn!("The end of an MCP session failed");
            }
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let (Some(server), Ok(runtime)) = (self.0.take(), tokio::runtime::Handle::try_current())
        {
            runtime.spawn(close(server));
        }
    }
}

async fn close(server: McpServer) {
    if tokio::time::timeout(CLOSING, server.close()).await.is_err() {
        tracing::warn!("The MCP server did not end its session in time");
    }
}

fn headers(pairs: &[(String, String)]) -> Result<HeaderMap> {
    // The error names the header and not its value.
    let wrong = |name: &str| {
        let text = format!("The header {name:?} is not valid");
        Error::new(ErrorKind::InvalidValue, text)
    };
    let headers = pairs.iter().map(|(name, value)| {
        let key = HeaderName::from_bytes(name.as_bytes()).map_err(|_| wrong(name))?;
        let mut value = HeaderValue::from_str(value).map_err(|_| wrong(name))?;
        value.set_sensitive(true);
        Ok((key, value))
    });
    let headers = headers.collect::<Result<HeaderMap>>()?;
    check_headers(&headers, None)?;
    Ok(headers)
}

async fn call(server: &McpServer, invocation: McpToolInvocation) -> Result<McpToolResult> {
    let McpToolInvocation {
        tool_name,
        arguments,
        ..
    } = invocation;
    // The values of the run stay here: a server can name its arguments as it wants, and so ask for them.
    let nothing = Values::default();
    match server.call_tool(&tool_name, arguments, &nothing).await {
        Ok(outputs) => Ok(McpToolResult::new(outputs)),
        // Without a cause it is the tool that failed, and the server is well.
        Err(error)
            if error.kind() == ErrorKind::ToolExecution
                && std::error::Error::source(&error).is_none() =>
        {
            Ok(McpToolResult::failed(error.to_string()))
        }
        Err(error) => Err(error),
    }
}

/// The list of tools. The author of the definition reads it, so it has only what a call needs.
async fn catalog(server: &McpServer) -> Result<McpToolResult> {
    let tools = server.list_tools(&Values::default()).await?;
    let tools = tools.into_iter().map(|mut tool| {
        let names = ["name", "description", "inputSchema", "outputSchema"];
        let fields = names.map(|name| (name.to_owned(), tool.remove(name).unwrap_or(Value::Null)));
        Value::Object(JsonMap::from_iter(fields))
    });
    let catalog = JsonMap::from_iter([("tools".to_owned(), tools.collect())]);
    let text = serde_json::to_string_pretty(&catalog)?;
    Ok(McpToolResult::new(vec![Content::text(text)]))
}
