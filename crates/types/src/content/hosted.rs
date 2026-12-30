//! Work that the provider did itself. These contents tell about it; nobody runs them here.

use serde::Serialize;
use serde_json::Value;

use super::{Arguments, Content};
use crate::{Letters, spaced_json};

/// What a tool of the provider gave: a content, plain JSON, or a list of both.
#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
pub enum ToolOutput {
    /// A content.
    Content(Box<Content>),
    /// A list.
    List(Vec<ToolOutput>),
    /// JSON that is not a content.
    Json(Value),
}

impl ToolOutput {
    /// True when this output is exactly this JSON. A content is never plain JSON, also when it looks the same.
    fn is_json(&self, json: &Value) -> bool {
        match (self, json) {
            (Self::Json(own), json) => own == json,
            (Self::List(items), Value::Array(values)) => {
                items.len() == values.len()
                    && items
                        .iter()
                        .zip(values)
                        .all(|(item, value)| item.is_json(value))
            }
            _ => false,
        }
    }

    /// The output as contents.
    ///
    /// Contents stay as they are, a text becomes one text part, an empty list gives no part, and other JSON becomes a text.
    #[must_use]
    pub fn into_contents(self) -> Vec<Content> {
        let text = |value: Value| match value {
            Value::Null => Content::text(""),
            Value::String(text) => Content::text(text),
            other => Content::text(spaced_json(&other, Letters::Ascii, false)),
        };
        match self {
            Self::Content(content) => vec![*content],
            Self::Json(Value::Array(items)) if items.is_empty() => Vec::new(),
            Self::Json(value) => vec![text(value)],
            Self::List(items) if items.iter().all(|item| matches!(item, Self::Content(_))) => {
                items.into_iter().flat_map(Self::into_contents).collect()
            }
            list @ Self::List(_) => vec![text(serde_json::to_value(list).unwrap_or_default())],
        }
    }
}

/// A list of plain JSON has two forms, [`ToolOutput::List`] and one JSON array. They are the same output, and a list that was
/// written and read again must be equal to the first one.
impl PartialEq for ToolOutput {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Content(one), Self::Content(other)) => one == other,
            (Self::List(one), Self::List(other)) => one == other,
            (Self::Json(one), other) => other.is_json(one),
            (one, Self::Json(other)) => one.is_json(other),
            _ => false,
        }
    }
}

impl From<Content> for ToolOutput {
    fn from(content: Content) -> Self {
        Self::Content(Box::new(content))
    }
}

impl From<Value> for ToolOutput {
    fn from(value: Value) -> Self {
        Self::Json(value)
    }
}

impl From<&str> for ToolOutput {
    fn from(text: &str) -> Self {
        Self::Json(Value::from(text))
    }
}

impl From<String> for ToolOutput {
    fn from(text: String) -> Self {
        Self::Json(Value::from(text))
    }
}

impl From<Vec<Content>> for ToolOutput {
    fn from(contents: Vec<Content>) -> Self {
        Self::List(
            contents
                .into_iter()
                .map(|content| Self::Content(Box::new(content)))
                .collect(),
        )
    }
}

/// The provider ran code.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct CodeInterpreterCall {
    /// The id that links the call with its result.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub call_id: Option<String>,
    /// The code and its files.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inputs: Option<Vec<Content>>,
    /// The state of the item at the provider.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
}

/// What the code wrote.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct CodeInterpreterResult {
    /// The id of the call.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub call_id: Option<String>,
    /// Texts, images and files.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outputs: Option<Vec<Content>>,
    /// The state of the item at the provider.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
}

/// The provider draws an image.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ImageGenerationCall {
    /// The id of the image.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_id: Option<String>,
}

/// An image that the provider drew.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ImageGenerationResult {
    /// The id of the image.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_id: Option<String>,
    /// The image.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outputs: Option<ToolOutput>,
}

/// The provider searched.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct SearchCall {
    /// The id that links the call with its result.
    pub call_id: String,
    /// The kind of search, for example `web_search`.
    pub tool_name: String,
    /// What it searched for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arguments: Option<Arguments>,
    /// The state of the item at the provider.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
}

/// What a search found.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct SearchResult {
    /// The id of the call.
    pub call_id: String,
    /// The kind of search.
    pub tool_name: String,
    /// The result as the provider gave it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    /// The result as contents.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<Content>>,
    /// The state of the item at the provider.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
}

/// The provider ran commands.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ShellCall {
    /// The id that links the call with its result.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub call_id: Option<String>,
    /// The commands.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commands: Option<Vec<String>>,
    /// The time limit in milliseconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<i64>,
    /// The longest output.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_output_length: Option<i64>,
    /// The state of the item at the provider.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
}

/// What the commands wrote.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ShellResult {
    /// The id of the call.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub call_id: Option<String>,
    /// One output for each command.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outputs: Option<Vec<Content>>,
    /// The longest output.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_output_length: Option<i64>,
}

/// What one command wrote.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ShellOutput {
    /// Normal output.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stdout: Option<String>,
    /// Error output.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stderr: Option<String>,
    /// The exit code.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i64>,
    /// The command ran into its time limit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timed_out: Option<bool>,
}

/// The provider called a tool of an MCP server.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct McpCall {
    /// The id that links the call with its result. It can be empty.
    pub call_id: String,
    /// The arguments.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arguments: Option<Arguments>,
    /// The name of the tool.
    pub tool_name: String,
    /// The name of the server.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server_name: Option<String>,
}

/// What a tool of an MCP server gave.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct McpResult {
    /// The id of the call.
    pub call_id: String,
    /// The output.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<ToolOutput>,
}
