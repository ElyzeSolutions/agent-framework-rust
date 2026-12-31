//! Tools that Google runs. Put them into the tools of an agent or of a request.

use std::fmt;
use std::time::Duration;

use agent_framework_core::Tool;
use agent_framework_core::types::{JsonMap, ShownUri};
use serde_json::{Map, Value, json};

/// A tool with one field. A setting without a value is left out.
fn tool(name: &str, settings: Value) -> Tool {
    Tool::service(Map::from_iter([(name.to_owned(), settings)]))
}

fn settings<const N: usize>(fields: [(&str, Option<Value>); N]) -> Value {
    let fields = fields.into_iter();
    let fields = fields.filter_map(|(name, value)| Some((name.to_owned(), value?)));
    fields.collect::<JsonMap>().into()
}

/// The model writes code and Google runs it.
#[must_use]
pub fn code_execution() -> Tool {
    tool("codeExecution", json!({}))
}

/// The model reads the pages behind the addresses in the conversation.
#[must_use]
pub fn url_context() -> Tool {
    tool("urlContext", json!({}))
}

/// The model searches with Google.
#[derive(Debug, Clone, Default)]
pub struct WebSearch {
    /// Search for pages. When both kinds are `false`, Google decides.
    pub pages: bool,
    /// Search for images.
    pub images: bool,
    /// Blocks pages that are phishing with this confidence or more, for example `BLOCK_LOW_AND_ABOVE`. Only at Vertex AI.
    pub blocking_confidence: Option<String>,
    /// Domains without results. Only at Vertex AI.
    pub exclude_domains: Vec<String>,
    /// Only results between these two times, as in RFC 3339. Not at Vertex AI.
    pub time_range: Option<(String, String)>,
}

impl From<WebSearch> for Tool {
    fn from(search: WebSearch) -> Self {
        let kinds = settings([
            ("webSearch", search.pages.then(|| json!({}))),
            ("imageSearch", search.images.then(|| json!({}))),
        ]);
        let domains = search.exclude_domains;
        let time = search.time_range;
        tool(
            "googleSearch",
            settings([
                (
                    "searchTypes",
                    (search.pages || search.images).then_some(kinds),
                ),
                (
                    "blockingConfidence",
                    search.blocking_confidence.map(Into::into),
                ),
                (
                    "excludeDomains",
                    (!domains.is_empty()).then(|| domains.into()),
                ),
                (
                    "timeRangeFilter",
                    time.map(|(start, end)| json!({"startTime": start, "endTime": end})),
                ),
            ]),
        )
    }
}

/// The model uses the tools of an MCP server. Google connects to it.
#[derive(Clone, Default)]
pub struct HostedMcpServer {
    /// The address of the server.
    pub url: String,
    /// A name for people.
    pub name: Option<String>,
    /// Headers for the server, for example with a key.
    pub headers: Vec<(String, String)>,
    /// The longest time for a request.
    pub timeout: Option<Duration>,
    /// The longest silence of a stream.
    pub sse_read_timeout: Option<Duration>,
    /// Ends the session at the server when the connection closes.
    pub terminate_on_close: Option<bool>,
}

impl HostedMcpServer {
    /// A server without any other setting.
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            ..Self::default()
        }
    }
}

/// A header and the address can hold a key, so only the names and the plain address are shown.
impl fmt::Debug for HostedMcpServer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<_> = self.headers.iter().map(|(name, _)| name).collect();
        f.debug_struct("HostedMcpServer")
            .field("url", &ShownUri(&self.url))
            .field("name", &self.name)
            .field("headers", &names)
            .finish_non_exhaustive()
    }
}

impl From<HostedMcpServer> for Tool {
    fn from(server: HostedMcpServer) -> Self {
        // The JSON of Google writes a time as seconds with an `s`.
        let time = |time: Option<Duration>| time.map(|it| format!("{}s", it.as_secs_f64()).into());
        let headers = server.headers.into_iter();
        let headers: JsonMap = headers.map(|(name, value)| (name, value.into())).collect();
        let transport = settings([
            ("url", Some(server.url.into())),
            ("headers", (!headers.is_empty()).then(|| headers.into())),
            ("timeout", time(server.timeout)),
            ("sseReadTimeout", time(server.sse_read_timeout)),
            (
                "terminateOnClose",
                server.terminate_on_close.map(Into::into),
            ),
        ]);
        let server = settings([
            ("name", server.name.map(Into::into)),
            ("streamableHttpTransport", Some(transport)),
        ]);
        tool("mcpServers", json!([server]))
    }
}

/// The model searches in files that you uploaded to a store. Not at Vertex AI.
#[derive(Debug, Clone, Default)]
pub struct FileSearch {
    /// The names of the stores, for example `fileSearchStores/my-store-123`.
    pub store_names: Vec<String>,
    /// The largest number of pieces of text.
    pub top_k: Option<u32>,
    /// A rule for the metadata of the files. See <https://google.aip.dev/160>.
    pub metadata_filter: Option<String>,
}

impl From<FileSearch> for Tool {
    fn from(search: FileSearch) -> Self {
        let stores = search.store_names;
        tool(
            "fileSearch",
            settings([
                (
                    "fileSearchStoreNames",
                    (!stores.is_empty()).then(|| stores.into()),
                ),
                ("topK", search.top_k.map(Into::into)),
                ("metadataFilter", search.metadata_filter.map(Into::into)),
            ]),
        )
    }
}

/// The model uses Google Maps.
#[derive(Clone, Default)]
pub struct MapsGrounding {
    /// The answer has a token that shows a map.
    pub enable_widget: Option<bool>,
    /// How Google signs in at the Maps API, as JSON of the REST API. Only at Vertex AI.
    pub auth_config: Option<JsonMap>,
}

/// The sign-in can hold a key, so it is not shown.
impl fmt::Debug for MapsGrounding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MapsGrounding")
            .field("enable_widget", &self.enable_widget)
            .field("has_auth_config", &self.auth_config.is_some())
            .finish()
    }
}

impl From<MapsGrounding> for Tool {
    fn from(maps: MapsGrounding) -> Self {
        tool(
            "googleMaps",
            settings([
                ("enableWidget", maps.enable_widget.map(Into::into)),
                ("authConfig", maps.auth_config.map(Into::into)),
            ]),
        )
    }
}
