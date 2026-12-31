//! Tools that Foundry runs. Your program only describes them.
//!
//! Each one becomes a [`Tool`]: `Tool::from(...)`, or `Tool::try_from(...)` when it can be wrong. The field `more` has settings that this
//! version does not know.

mod bing;
mod connected;
mod files;
mod mcp;
mod openapi;

use agent_framework_core::Tool;
use agent_framework_core::types::JsonMap;
use serde_json::Value;

pub use agent_framework_openai::request::{
    ImageGeneration, McpApproval, UserLocation, computer, hosted_shell, tool_search,
};
pub use bing::{BingCustomSearch, BingGrounding, BingSettings, WebSearch};
pub use connected::{
    A2aAgent, AzureAiSearch, ComputerUse, MemorySearch, browser_automation,
    browser_automation_preview, fabric, sharepoint,
};
pub use files::{CodeInterpreter, FileId, FileSearch};
pub use mcp::HostedMcpServer;
pub use openapi::{OpenApi, OpenApiLogin, StructuredOutput};

/// The settings of a tool. A setting without a value is left out.
struct Fields(JsonMap);

impl Fields {
    fn new(more: JsonMap) -> Self {
        Self(more)
    }

    fn with(mut self, key: &str, value: impl Into<Value>) -> Self {
        self.0.insert(key.to_owned(), value.into());
        self
    }

    fn maybe(self, key: &str, value: Option<impl Into<Value>>) -> Self {
        match value {
            Some(value) => self.with(key, value),
            None => self,
        }
    }

    /// An empty text is no value.
    fn text(self, key: &str, value: Option<String>) -> Self {
        self.maybe(key, value.filter(|text| !text.is_empty()))
    }

    /// A tool with these settings at its top.
    fn tool(self, kind: &str) -> Tool {
        Tool::service(self.with("type", kind).0)
    }

    /// A tool with these settings in an object with the name of the tool.
    fn nested(self, kind: &str) -> Tool {
        Self::new(JsonMap::new()).with(kind, self.0).tool(kind)
    }
}

/// The object that names a connection of the project.
fn connection(id: impl Into<String>) -> JsonMap {
    let connection = Fields::new(JsonMap::new());
    connection.with("project_connection_id", id.into()).0
}
