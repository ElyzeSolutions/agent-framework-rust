//! The tools of an agent.

use agent_framework_core::types::{Error, Result};

use super::reader::{Fields, Part, Source, plain};
use super::{ConnectionDefinition, PropertySchema, from_value, show_only};
use crate::value::Record;

/// A tool of an agent.
#[derive(Clone, PartialEq, Default)]
pub struct ToolDefinition {
    /// The name for the model.
    pub name: Option<String>,
    /// The description for the model.
    pub description: Option<String>,
    /// The names of functions that the program can have for the tool. The first one that it has does the work.
    pub bindings: Vec<Binding>,
    /// The kind of the tool with its fields.
    pub kind: ToolKind,
}

/// The kinds of tools.
#[derive(Clone, PartialEq)]
#[non_exhaustive]
pub enum ToolKind {
    /// A function of the program.
    Function {
        /// The arguments.
        parameters: Option<PropertySchema>,
        /// The service follows the schema exactly.
        strict: bool,
    },
    /// A search in the web, by the service of the model.
    WebSearch {
        /// How to reach the search.
        connection: Option<ConnectionDefinition>,
        /// Options of the service.
        options: Record,
    },
    /// A search in files, by the service of the model.
    FileSearch(FileSearch),
    /// An MCP server that the service of the model calls.
    Mcp(McpServerDefinition),
    /// A place where the service of the model runs code.
    CodeInterpreter {
        /// The files that the code can read.
        file_ids: Vec<String>,
    },
    /// A web interface with a description in `OpenAPI`.
    OpenApi {
        /// How to reach it.
        connection: Option<ConnectionDefinition>,
        /// The description or its address.
        specification: Option<String>,
    },
    /// A tool of the service with its own name.
    Custom {
        /// How to reach it.
        connection: Option<ConnectionDefinition>,
        /// Options of the tool.
        options: Record,
    },
    /// Another kind. No agent can have it.
    Other(String),
}

/// A search in files.
#[derive(Clone, PartialEq, Default)]
pub struct FileSearch {
    /// How to reach the search.
    pub connection: Option<ConnectionDefinition>,
    /// The stores to search in.
    pub vector_store_ids: Vec<String>,
    /// The most results.
    pub maximum_result_count: Option<u32>,
    /// What sorts the results.
    pub ranker: Option<String>,
    /// A result with a lower score does not count.
    pub score_threshold: Option<f64>,
    /// Which files count.
    pub filters: Record,
}

/// An MCP server.
#[derive(Clone, PartialEq, Default)]
pub struct McpServerDefinition {
    /// How to reach the server.
    pub connection: Option<ConnectionDefinition>,
    /// The name of the server.
    pub server_name: Option<String>,
    /// What the server is for.
    pub server_description: Option<String>,
    /// Which calls need a yes of a person.
    pub approval_mode: Option<ApprovalMode>,
    /// The only tools that the model sees. Empty: all.
    pub allowed_tools: Vec<String>,
    /// The address.
    pub url: Option<String>,
}

/// Which calls of an MCP server need a yes of a person.
#[derive(Clone, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub enum ApprovalMode {
    /// Each call.
    Always,
    /// No call.
    Never,
    /// It depends on the tool.
    Specify {
        /// Tools that need a yes.
        always: Vec<String>,
        /// Tools that need none.
        never: Vec<String>,
    },
    /// Another mode. The service decides.
    Other(String),
}

/// A name for a tool, and the input that belongs to it.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Binding {
    /// The name.
    pub name: Option<String>,
    /// The input.
    pub input: Option<String>,
}

impl Default for ToolKind {
    fn default() -> Self {
        Self::Other(String::new())
    }
}

impl ToolKind {
    /// The kind as a word.
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::Function { .. } => "function",
            Self::WebSearch { .. } => "web_search",
            Self::FileSearch(_) => "file_search",
            Self::Mcp(_) => "mcp",
            Self::CodeInterpreter { .. } => "code_interpreter",
            Self::OpenApi { .. } => "openapi",
            Self::Custom { .. } => "custom",
            Self::Other(kind) => kind,
        }
    }

    fn read(fields: &Fields<'_>) -> Result<Self> {
        let options = || Ok::<_, Error>(fields.record("options")?.unwrap_or_default());
        Ok(match fields.kind().as_str() {
            "function" => Self::Function {
                parameters: fields.part("parameters")?,
                strict: fields.boolean("strict")?.unwrap_or_default(),
            },
            "websearch" => Self::WebSearch {
                connection: fields.part("connection")?,
                options: options()?,
            },
            "filesearch" => {
                let count = fields.whole("maximumResultCount")?;
                Self::FileSearch(FileSearch {
                    connection: fields.part("connection")?,
                    vector_store_ids: fields.texts("vectorStoreIds")?,
                    maximum_result_count: count.or(fields.whole("maxResults")?),
                    ranker: fields.text("ranker")?,
                    score_threshold: fields.number("scoreThreshold")?,
                    filters: fields.record("filters")?.unwrap_or_default(),
                })
            }
            "mcp" => Self::Mcp(McpServerDefinition {
                connection: fields.part("connection")?,
                server_name: fields.text("serverName")?,
                server_description: fields.text("serverDescription")?,
                approval_mode: fields.part("approvalMode")?,
                allowed_tools: fields.texts("allowedTools")?,
                url: fields.text("url")?,
            }),
            "codeinterpreter" => Self::CodeInterpreter {
                file_ids: fields.texts("fileIds")?,
            },
            "openapi" => Self::OpenApi {
                connection: fields.part("connection")?,
                specification: fields.text("specification")?,
            },
            "custom" => Self::Custom {
                connection: fields.part("connection")?,
                options: options()?,
            },
            _ => Self::Other(fields.text("kind")?.unwrap_or_default()),
        })
    }
}

impl std::fmt::Debug for ToolKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

show_only!(ToolDefinition: name kind);
show_only!(FileSearch: vector_store_ids);
show_only!(McpServerDefinition: server_name approval_mode);
from_value!(ToolDefinition ApprovalMode Binding);

impl Part for ToolDefinition {
    fn read(source: Source<'_>) -> Result<Self> {
        let fields = source.fields()?;
        let tool = Self {
            name: fields.name()?,
            description: fields.text("description")?,
            bindings: fields.parts("bindings")?,
            kind: ToolKind::read(&fields)?,
        };
        fields.finish();
        Ok(tool)
    }
}

impl Part for Binding {
    fn read(source: Source<'_>) -> Result<Self> {
        // `get_weather: get_weather` in a map is the short form of `{name: get_weather, input: get_weather}`.
        if let Some(short) = source.short_form("input") {
            return short;
        }
        let fields = source.fields()?;
        let binding = Self {
            name: fields.name()?,
            input: fields.text("input")?,
        };
        fields.get("kind");
        fields.finish();
        Ok(binding)
    }
}

impl ApprovalMode {
    /// The mode as a word.
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::Always => "always",
            Self::Never => "never",
            Self::Specify { .. } => "specify",
            Self::Other(kind) => kind,
        }
    }
}

impl Part for ApprovalMode {
    fn read(source: Source<'_>) -> Result<Self> {
        if let Some(short) = source.short_form("kind") {
            return short;
        }
        let fields = source.fields()?;
        let kind = plain(&fields.text("kind")?.unwrap_or_default());
        // .NET has long names: `HostedMcpServerToolRequireSpecificApprovalMode`.
        let word = kind.trim_start_matches("hosted");
        let word = word.trim_start_matches("mcpservertool");
        let mode = match word.trim_end_matches("approvalmode") {
            "always" | "alwaysrequire" => Self::Always,
            "never" | "neverrequire" => Self::Never,
            "specify" | "requirespecific" => {
                let either = |name, other| -> Result<Vec<String>> {
                    let tools = fields.texts(name)?;
                    let more = fields.texts(other)?;
                    Ok(if tools.is_empty() { more } else { tools })
                };
                Self::Specify {
                    always: either(
                        "alwaysRequireApprovalTools",
                        "AlwaysRequireApprovalToolNames",
                    )?,
                    never: either("neverRequireApprovalTools", "NeverRequireApprovalToolNames")?,
                }
            }
            _ => Self::Other(fields.text("kind")?.unwrap_or_default()),
        };
        fields.finish();
        Ok(mode)
    }
}
