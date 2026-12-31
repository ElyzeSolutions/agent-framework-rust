//! The border to a crate that decides who may read what a server says.

use agent_framework_core::ToolContext;
use agent_framework_core::types::{Content, JsonMap, Result};
use serde_json::Value;

use crate::RemoteTool;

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
}
