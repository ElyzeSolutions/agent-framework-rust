//! Tools that need a connection of the project, and tools for a computer.

use std::fmt;

use agent_framework_core::Tool;
use agent_framework_core::types::{JsonMap, ShownUri};

use super::{Fields, connection};

/// Searches an index of Azure AI Search.
#[derive(Debug, Clone, Default)]
pub struct AzureAiSearch {
    /// The connection of the project to the search service.
    pub connection_id: String,
    /// The name of the index.
    pub index_name: String,
    /// The kind of query: `simple`, `semantic`, `vector`, `vector_simple_hybrid` or `vector_semantic_hybrid`.
    pub query_type: Option<String>,
    /// How many documents.
    pub top_k: Option<u32>,
    /// Which documents count, as an `OData` filter.
    pub filter: Option<String>,
    /// The index as an asset of the project.
    pub index_asset_id: Option<String>,
    /// More settings of the index.
    pub more: JsonMap,
}

impl From<AzureAiSearch> for Tool {
    fn from(tool: AzureAiSearch) -> Self {
        let index = Fields::new(tool.more)
            .with("project_connection_id", tool.connection_id)
            .with("index_name", tool.index_name)
            .maybe("query_type", tool.query_type)
            .maybe("top_k", tool.top_k)
            .maybe("filter", tool.filter)
            .maybe("index_asset_id", tool.index_asset_id);
        Fields::new(JsonMap::new())
            .with("indexes", vec![index.0])
            .nested("azure_ai_search")
    }
}

fn with_connection(kind: &str, connection_id: impl Into<String>) -> Tool {
    Fields::new(JsonMap::new())
        .with("project_connections", vec![connection(connection_id)])
        .nested(kind)
}

/// Searches a `SharePoint` site. The tool is a preview.
#[must_use]
pub fn sharepoint(connection_id: impl Into<String>) -> Tool {
    with_connection("sharepoint_grounding_preview", connection_id)
}

/// Asks a data agent of Microsoft Fabric. The tool is a preview.
#[must_use]
pub fn fabric(connection_id: impl Into<String>) -> Tool {
    with_connection("fabric_dataagent_preview", connection_id)
}

/// Uses a browser of a Playwright workspace. An answer can have the address of a live view: everybody who has it can use the browser, so
/// treat it as a secret.
#[must_use]
pub fn browser_automation(connection_id: impl Into<String>) -> Tool {
    browser("browser_automation", connection_id)
}

/// The preview of [`browser_automation`]. The package for Python has only this one.
#[must_use]
pub fn browser_automation_preview(connection_id: impl Into<String>) -> Tool {
    browser("browser_automation_preview", connection_id)
}

fn browser(kind: &str, connection_id: impl Into<String>) -> Tool {
    Fields::new(JsonMap::new())
        .with("connection", connection(connection_id))
        .nested(kind)
}

/// Remembers facts about a person in a memory store of the project. The tool is a preview.
#[derive(Clone, Default)]
pub struct MemorySearch {
    /// The name of the store.
    pub memory_store_name: String,
    /// Whose memories these are, for example the id of a user. `{{$userId}}` is the person who is signed in.
    pub scope: String,
    /// How the store is searched, for example `max_memories`.
    pub search_options: Option<JsonMap>,
    /// How many seconds without a message pass before the store learns.
    pub update_delay: Option<u32>,
    /// More settings.
    pub more: JsonMap,
}

/// The scope is about a person, so it is not shown.
impl fmt::Debug for MemorySearch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MemorySearch")
            .field("memory_store_name", &self.memory_store_name)
            .field("update_delay", &self.update_delay)
            .finish_non_exhaustive()
    }
}

impl From<MemorySearch> for Tool {
    fn from(tool: MemorySearch) -> Self {
        Fields::new(tool.more)
            .with("memory_store_name", tool.memory_store_name)
            .with("scope", tool.scope)
            .maybe("search_options", tool.search_options)
            .maybe("update_delay", tool.update_delay)
            .tool("memory_search_preview")
    }
}

/// Uses a computer with a screen of this size. The tool is a preview; [`computer`](super::computer) is its newer form.
#[derive(Debug, Clone, Default)]
pub struct ComputerUse {
    /// The kind of computer: `windows`, `mac`, `linux`, `ubuntu` or `browser`.
    pub environment: String,
    /// The width of the screen in points.
    pub display_width: u32,
    /// The height of the screen in points.
    pub display_height: u32,
    /// More settings.
    pub more: JsonMap,
}

impl From<ComputerUse> for Tool {
    fn from(tool: ComputerUse) -> Self {
        Fields::new(tool.more)
            .with("environment", tool.environment)
            .with("display_width", tool.display_width)
            .with("display_height", tool.display_height)
            .tool("computer_use_preview")
    }
}

/// Asks another agent with the A2A protocol. The tool is a preview.
#[derive(Clone, Default)]
pub struct A2aAgent {
    /// The address of the agent.
    pub base_url: Option<String>,
    /// The path of its card. The default of the service is `/.well-known/agent-card.json`.
    pub agent_card_path: Option<String>,
    /// The connection of the project with the login for the agent.
    pub project_connection_id: Option<String>,
    /// More settings.
    pub more: JsonMap,
}

/// The query of the address can have a key, so it is not shown.
impl fmt::Debug for A2aAgent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("A2aAgent")
            .field("base_url", &self.base_url.as_deref().map(ShownUri))
            .field("project_connection_id", &self.project_connection_id)
            .finish_non_exhaustive()
    }
}

impl From<A2aAgent> for Tool {
    fn from(tool: A2aAgent) -> Self {
        Fields::new(tool.more)
            .maybe("base_url", tool.base_url)
            .maybe("agent_card_path", tool.agent_card_path)
            .maybe("project_connection_id", tool.project_connection_id)
            .tool("a2a_preview")
    }
}
