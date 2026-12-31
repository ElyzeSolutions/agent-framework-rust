//! Tools that the service has, and the tool that runs its shell commands on this machine.

use agent_framework_core::types::{Error, ErrorKind, Result, ShownUri};
use agent_framework_core::{Tool, ToolRunner};

use super::item::Item;
use super::tools::SHELL;

/// Runs code in the sandbox of the service.
#[must_use]
pub fn code_interpreter() -> Tool {
    let item = Item::new("code_execution_20250825").with("name", "code_execution");
    Tool::service(item.into_map())
}

/// Searches the web. [`web_search_version`] takes another version of the tool.
#[must_use]
pub fn web_search() -> Tool {
    web_search_version("web_search_20250305")
}

/// Searches the web with this version of the tool, for example `web_search_20260318`. A newer one needs a newer model.
#[must_use]
pub fn web_search_version(version: &str) -> Tool {
    Tool::service(Item::new(version).with("name", "web_search").into_map())
}

/// Makes a tool of this program the shell of the model.
///
/// The model knows the tool as `bash` and has learned how to use it, so the service ignores the description and the schema. The
/// arguments are `command` with a text, or `restart` with `true`. The name of the tool stays. For another version of the service, set
/// the property `type`, for example `bash_20241022`.
///
/// # Errors
///
/// [`ErrorKind::InvalidValue`]: the tool has no code in this program.
pub fn shell(tool: Tool) -> Result<Tool> {
    if !matches!(tool.runner(), ToolRunner::Local(_)) {
        let text = "Shell tool requires an executable function.";
        return Err(Error::new(ErrorKind::InvalidValue, text));
    }
    Ok(tool.with_kind(SHELL))
}

/// A server with tools that the service calls itself (the MCP connector).
#[derive(Clone)]
pub struct HostedMcpServer {
    name: String,
    url: String,
    allowed_tools: Vec<String>,
    authorization_token: Option<String>,
}

impl HostedMcpServer {
    /// A server at this address. Spaces in the name become `_`.
    pub fn new(name: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            name: name.into().replace(' ', "_"),
            url: url.into(),
            allowed_tools: Vec::new(),
            authorization_token: None,
        }
    }

    /// The model can use only these tools. Without this, it can use all.
    #[must_use]
    pub fn allowed_tools<N: Into<String>>(mut self, names: impl IntoIterator<Item = N>) -> Self {
        self.allowed_tools = names.into_iter().map(Into::into).collect();
        self
    }

    /// The token for the server. The service sends it there.
    #[must_use]
    pub fn authorization_token(mut self, token: impl Into<String>) -> Self {
        self.authorization_token = Some(token.into()).filter(|token| !token.is_empty());
        self
    }
}

impl From<HostedMcpServer> for Tool {
    fn from(server: HostedMcpServer) -> Self {
        let allowed = Some(server.allowed_tools).filter(|names| !names.is_empty());
        let token = server.authorization_token;
        let headers = token.map(|token| serde_json::json!({"authorization": token}));
        let item = Item::new("mcp")
            .with("server_label", server.name)
            .with("server_url", server.url)
            .maybe("allowed_tools", allowed)
            .maybe("headers", headers);
        Self::service(item.into_map())
    }
}

/// The token is a secret, so it is not shown.
impl std::fmt::Debug for HostedMcpServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostedMcpServer")
            .field("name", &self.name)
            .field("url", &ShownUri(&self.url))
            .field("allowed_tools", &self.allowed_tools)
            .finish_non_exhaustive()
    }
}
