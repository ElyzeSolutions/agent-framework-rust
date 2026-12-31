//! Tools that the service runs, and its shell tool with the code of this program.

use std::collections::BTreeMap;
use std::fmt;

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result, ShownUri, with_property};
use agent_framework_core::{Tool, ToolRunner};
use serde_json::Value;

use super::item::{Item, not_empty};
use super::tools::SHELL;

fn service(item: Item) -> Tool {
    Tool::service(item.into_map())
}

/// The model uses a computer. Your program does the actions and answers with a screenshot. Look at the safety checks of a call before
/// you do its actions.
#[must_use]
pub fn computer() -> Tool {
    service(Item::new("computer"))
}

/// The model searches for hidden tools. A request with a hidden tool gets it alone, so you need it only to choose its place.
#[must_use]
pub fn tool_search() -> Tool {
    Tool::service(super::tools::search())
}

/// The service runs code that the model wrote.
#[derive(Debug, Clone, Default)]
pub struct CodeInterpreter {
    /// Files that the code can read.
    pub file_ids: Vec<String>,
    /// The container of the code. `None` is a container that the service makes.
    pub container: Option<JsonMap>,
}

impl From<CodeInterpreter> for Tool {
    fn from(tool: CodeInterpreter) -> Self {
        let mut container = tool
            .container
            .unwrap_or_else(|| Item::new("auto").into_map());
        if !tool.file_ids.is_empty() {
            container.insert("file_ids".to_owned(), tool.file_ids.into());
        }
        service(Item::new("code_interpreter").with("container", container))
    }
}

/// The service searches the web.
#[derive(Debug, Clone, Default)]
pub struct WebSearch {
    /// Where the person is.
    pub user_location: Option<UserLocation>,
    /// How much of the pages the model reads: `low`, `medium` or `high`.
    pub search_context_size: Option<String>,
    /// More filters, for example the allowed domains.
    pub filters: Option<JsonMap>,
}

/// Where a person is, more or less.
#[derive(Debug, Clone, Default)]
pub struct UserLocation {
    /// The city.
    pub city: Option<String>,
    /// The country, for example `CH`.
    pub country: Option<String>,
    /// The region.
    pub region: Option<String>,
    /// The time zone, for example `Europe/Zurich`.
    pub timezone: Option<String>,
}

impl From<WebSearch> for Tool {
    fn from(tool: WebSearch) -> Self {
        let location = tool.user_location.map(|place| {
            Item::new("approximate")
                .with("city", place.city)
                .with("country", place.country)
                .with("region", place.region)
                .with("timezone", place.timezone)
                .into_map()
        });
        let filters = tool.filters.filter(|filters| !filters.is_empty());
        service(
            Item::new("web_search")
                .maybe("user_location", location)
                .maybe(
                    "search_context_size",
                    not_empty(tool.search_context_size.as_deref()),
                )
                .maybe("filters", filters),
        )
    }
}

/// The service searches in files that you gave it.
#[derive(Debug, Clone, Default)]
pub struct FileSearch {
    /// The stores with the files.
    pub vector_store_ids: Vec<String>,
    /// The most results. `None` is the default of the service.
    pub max_num_results: Option<u32>,
    /// Which files count, by their attributes.
    pub filters: Option<JsonMap>,
    /// How the service orders the results, for example `score_threshold`.
    pub ranking_options: Option<JsonMap>,
}

impl From<FileSearch> for Tool {
    fn from(tool: FileSearch) -> Self {
        service(
            Item::new("file_search")
                .with("vector_store_ids", tool.vector_store_ids)
                .maybe("max_num_results", tool.max_num_results)
                .maybe("filters", tool.filters)
                .maybe("ranking_options", tool.ranking_options),
        )
    }
}

/// The service draws images.
#[derive(Debug, Clone, Default)]
pub struct ImageGeneration {
    /// The size, for example `1536x1024` or `auto`.
    pub size: Option<String>,
    /// The format: `png`, `jpeg` or `webp`.
    pub output_format: Option<String>,
    /// The model that draws.
    pub model: Option<String>,
    /// The quality: `low`, `medium`, `high` or `auto`.
    pub quality: Option<String>,
    /// How many images arrive before the final one.
    pub partial_images: Option<u32>,
    /// The background: `transparent`, `opaque` or `auto`.
    pub background: Option<String>,
    /// How strict the filter is: `auto` or `low`.
    pub moderation: Option<String>,
    /// How much the image is compressed, 0 to 100.
    pub output_compression: Option<u32>,
    /// How exactly the style and the faces of input images stay: `high` or `low`.
    pub input_fidelity: Option<String>,
    /// The part of the input image that changes: an object with `image_url` or `file_id`.
    pub input_image_mask: Option<JsonMap>,
}

impl From<ImageGeneration> for Tool {
    fn from(tool: ImageGeneration) -> Self {
        let mut item = Item::new("image_generation");
        for (key, value) in [
            ("size", &tool.size),
            ("output_format", &tool.output_format),
            ("model", &tool.model),
            ("quality", &tool.quality),
            ("background", &tool.background),
            ("moderation", &tool.moderation),
            ("input_fidelity", &tool.input_fidelity),
        ] {
            item = item.maybe(key, not_empty(value.as_deref()));
        }
        service(
            item.maybe("partial_images", tool.partial_images)
                .maybe("output_compression", tool.output_compression)
                .maybe("input_image_mask", tool.input_image_mask),
        )
    }
}

/// The service calls the tools of an MCP server. For a server that your program calls itself, use an MCP client.
#[derive(Clone, Default)]
pub struct HostedMcpServer {
    /// The name of the server. The service gets it with `_` in the place of each space.
    pub name: String,
    /// The address of the server. It is empty for a connector.
    pub url: String,
    /// A connector of the service in the place of an address, for example `connector_googlecalendar`. The service gets the token of a
    /// header `Authorization: Bearer ...` in the form that a connector needs.
    pub connector_id: Option<String>,
    /// What the server is for.
    pub description: Option<String>,
    /// Whether a person must agree before a call. `None` is the default of the service.
    pub approval: Option<McpApproval>,
    /// The tools that the model may use. An empty list allows none; `None` allows all.
    pub allowed_tools: Option<Vec<String>>,
    /// Headers for the server. They can hold a secret.
    pub headers: BTreeMap<String, String>,
}

/// Which calls of an MCP server a person must allow.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum McpApproval {
    /// Each call.
    Always,
    /// No call.
    Never,
    /// Some tools need it, and some do not.
    Tools {
        /// These tools need it.
        always: Vec<String>,
        /// These tools do not.
        never: Vec<String>,
    },
}

/// The values of the headers are not shown.
impl fmt::Debug for HostedMcpServer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HostedMcpServer")
            .field("name", &self.name)
            .field("url", &ShownUri(&self.url))
            .field("connector_id", &self.connector_id)
            .field("description", &self.description)
            .field("approval", &self.approval)
            .field("allowed_tools", &self.allowed_tools)
            .field("headers", &self.headers.keys())
            .finish()
    }
}

impl From<HostedMcpServer> for Tool {
    fn from(server: HostedMcpServer) -> Self {
        let mut headers = server.headers;
        let mut token = None;
        if server.connector_id.is_some() {
            token = headers
                .iter()
                .find_map(|(name, value)| bearer_token(name, value));
            headers.retain(|name, value| bearer_token(name, value).is_none());
        }
        let headers = headers.into_iter();
        let headers: JsonMap = headers.map(|(name, value)| (name, value.into())).collect();
        service(
            Item::new("mcp")
                .with("server_label", server.name.replace(' ', "_"))
                .maybe("server_url", not_empty(Some(&server.url)))
                .maybe("connector_id", server.connector_id)
                .maybe("authorization", token)
                .maybe(
                    "server_description",
                    not_empty(server.description.as_deref()),
                )
                .maybe(
                    "headers",
                    Some(headers).filter(|headers| !headers.is_empty()),
                )
                .maybe("allowed_tools", server.allowed_tools)
                .maybe("require_approval", server.approval.and_then(approval)),
        )
    }
}

/// The token in a header `Authorization: Bearer ...`.
fn bearer_token(name: &str, value: &str) -> Option<String> {
    let (scheme, token) = value.trim().split_once(' ')?;
    let is_token =
        name.eq_ignore_ascii_case("authorization") && scheme.eq_ignore_ascii_case("bearer");
    is_token.then(|| token.trim().to_owned())
}

fn approval(approval: McpApproval) -> Option<Value> {
    let (always, never) = match approval {
        McpApproval::Always => return Some("always".into()),
        McpApproval::Never => return Some("never".into()),
        McpApproval::Tools { always, never } => (always, never),
    };
    let mut out = JsonMap::new();
    for (key, names) in [("always", always), ("never", never)] {
        if !names.is_empty() {
            let names = JsonMap::from_iter([("tool_names".to_owned(), names.into())]);
            out.insert(key.to_owned(), names.into());
        }
    }
    (!out.is_empty()).then(|| out.into())
}

/// The service runs shell commands in a container. `None` is a container that the service makes.
///
/// # Errors
///
/// The environment is `local`. Commands on this machine need your code: see [`local_shell`].
pub fn hosted_shell(environment: Option<JsonMap>) -> Result<Tool> {
    let environment = environment.unwrap_or_else(|| Item::new("container_auto").into_map());
    if environment.get("type").and_then(Value::as_str) == Some("local") {
        let text = "Local shell requires func. Provide func for local execution.";
        return Err(Error::new(ErrorKind::InvalidValue, text));
    }
    Ok(service(Item::new(SHELL).with("environment", environment)))
}

/// Makes the shell tool of the service from a tool of this program. The model sees the shell that it knows, and your code runs the
/// commands. The changed tool has the same code and the same counters.
///
/// The model can write any command, so ask a person: see [`Tool::needs_approval`].
///
/// # Errors
///
/// The tool has no code.
pub fn local_shell(tool: Tool) -> Result<Tool> {
    if !matches!(tool.runner(), ToolRunner::Local(_)) {
        let text = "Shell tool requires an executable function.";
        return Err(Error::new(ErrorKind::InvalidValue, text));
    }
    Ok(mark(tool, "shell_environment", Item::new("local").into()).with_kind(SHELL))
}

fn mark(tool: Tool, key: &str, value: Value) -> Tool {
    tool.change(|spec| {
        spec.additional_properties =
            with_property(&spec.additional_properties, "openai", key, value);
    })
}
