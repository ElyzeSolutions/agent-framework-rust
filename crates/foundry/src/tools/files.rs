//! Tools that work with files of the service.

use agent_framework_core::Tool;
use agent_framework_core::types::{Content, ContentKind, Error, JsonMap, Result};
use serde_json::Value;

use super::Fields;
use crate::project::wrong;

/// Names a file of the service: by its id, or by a content that has the id.
#[derive(Debug, Clone)]
pub enum FileId {
    /// The id.
    Id(String),
    /// A `hosted_file` content.
    Content(Box<Content>),
}

impl From<&str> for FileId {
    fn from(id: &str) -> Self {
        Self::Id(id.to_owned())
    }
}

impl From<String> for FileId {
    fn from(id: String) -> Self {
        Self::Id(id)
    }
}

impl From<Content> for FileId {
    fn from(content: Content) -> Self {
        Self::Content(Box::new(content))
    }
}

impl FileId {
    fn resolve(self) -> Result<String> {
        let id = match self {
            Self::Id(id) => id,
            Self::Content(content) => match content.kind {
                ContentKind::HostedFile(file) => file.file_id,
                _ => {
                    return Err(wrong(format!(
                        "Unsupported Content type '{}' for code interpreter file_ids. Only a hosted file is supported.",
                        content.type_name()
                    )));
                }
            },
        };
        if id.is_empty() {
            return Err(wrong("file_ids must not contain empty strings."));
        }
        Ok(id)
    }
}

/// Runs code that the model wrote.
#[derive(Debug, Clone, Default)]
pub struct CodeInterpreter {
    /// Files that the code can read.
    pub file_ids: Vec<FileId>,
    /// Settings of the container, for example `memory_limit`. The service makes the container.
    pub container: JsonMap,
    /// More settings of the tool.
    pub more: JsonMap,
}

/// Fails when a file has no id.
impl TryFrom<CodeInterpreter> for Tool {
    type Error = Error;

    fn try_from(tool: CodeInterpreter) -> Result<Self> {
        let ids = tool.file_ids.into_iter().map(FileId::resolve);
        let ids = ids.collect::<Result<Vec<_>>>()?;
        let mut container = tool.container;
        container
            .entry("type")
            .or_insert_with(|| Value::from("auto"));
        let container = Fields::new(container).maybe("file_ids", (!ids.is_empty()).then_some(ids));
        let tool = Fields::new(tool.more).with("container", container.0);
        Ok(tool.tool("code_interpreter"))
    }
}

/// Searches in files that you gave to the service.
#[derive(Debug, Clone, Default)]
pub struct FileSearch {
    /// The stores with the files. At least one.
    pub vector_store_ids: Vec<String>,
    /// The most results, 1 to 50.
    pub max_num_results: Option<u32>,
    /// How the service orders the results, for example `score_threshold`.
    pub ranking_options: Option<JsonMap>,
    /// Which files count, by their attributes.
    pub filters: Option<JsonMap>,
    /// More settings.
    pub more: JsonMap,
}

/// Fails without a store.
impl TryFrom<FileSearch> for Tool {
    type Error = Error;

    fn try_from(tool: FileSearch) -> Result<Self> {
        if tool.vector_store_ids.is_empty() {
            return Err(wrong(
                "File search tool requires 'vector_store_ids' to be specified.",
            ));
        }
        Ok(Fields::new(tool.more)
            .with("vector_store_ids", tool.vector_store_ids)
            .maybe("max_num_results", tool.max_num_results)
            .maybe("ranking_options", tool.ranking_options)
            .maybe("filters", tool.filters)
            .tool("file_search"))
    }
}
