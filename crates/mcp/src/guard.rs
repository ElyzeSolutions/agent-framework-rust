//! The border to a crate that decides who may read what a server says.

use agent_framework_core::types::{Content, JsonMap, Result};
use agent_framework_core::{Tool, ToolContext};
use serde_json::Value;

use crate::server::keys;
use crate::{RemoteKind, RemoteTool};

/// Looks at the tools and the answers of a server before the model gets them, for example to give them security labels.
///
/// Set it with [`McpServerBuilder::guard`](crate::McpServerBuilder::guard).
pub trait ServerGuard: Send + Sync {
    /// Writes facts into the `additional_properties` of a tool. It runs for each new tool after
    /// [`adapt`](crate::McpServerBuilder::adapt), and again for a known one each time the server sends its list. So it must give the
    /// same facts for the same definition.
    fn describe(&self, remote: &RemoteTool, properties: &mut JsonMap);

    /// Looks at what the model or the program gets of an answer, also when it is an error. A function of the program that reads the
    /// result ran before it.
    fn answer(&self, answer: ServerAnswer<'_>, contents: &mut Result<Vec<Content>>);
}

/// Where the contents of an answer come from and go to.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct ServerAnswer<'a> {
    /// The call that gets the contents. `None`: the program asked outside of a call.
    pub context: Option<&'a ToolContext>,
    /// The tool or the prompt that answered. `None`: a file of a skill.
    pub remote: Option<&'a RemoteTool>,
    /// The security label of the server, in the form of [`SECURITY_META`](crate::SECURITY_META). `None`: it sent none.
    pub label: Option<&'a Value>,
    /// The name of the server in the program.
    pub server: &'a str,
    /// Scheme, host and port of an HTTP server.
    pub url: Option<&'a str>,
}

impl ServerAnswer<'_> {
    /// True when this tool stands for the tool or the prompt that answered: the same name on the same server. Two servers can have a
    /// tool with the same name.
    #[must_use]
    pub fn is_from(&self, tool: &Tool) -> bool {
        let Some(remote) = self.remote else {
            return false;
        };
        let properties = &tool.spec().additional_properties;
        let text = |key| properties.get(key).and_then(Value::as_str);
        let is_tool = properties.get(keys::IS_TOOL) == Some(&Value::Bool(true));
        text(keys::REMOTE_NAME) == Some(remote.remote_name())
            && is_tool == (remote.kind() == RemoteKind::Tool)
            && text(keys::SERVER_NAME) == Some(self.server)
            && text(keys::SERVER_URL) == self.url
    }
}
