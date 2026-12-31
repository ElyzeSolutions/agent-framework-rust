//! The tools for the files of one folder.

use std::fmt::Write as _;
use std::sync::Arc;

use agent_framework_core::types::Content;
use agent_framework_core::{IntoToolOutput, Json, Tool, ToolError};
use serde::Deserialize;

use super::{schemas, texts};
use crate::files::answers::{
    Name, Replace, ReplaceLines, delete_answer, not_found, read_answer, search_answer,
};
use crate::files::{
    self, FileError, FileQuery, FileResult, FileSearchResult, FileStore, Glob, WriteMode,
    change_file, join, line_range, normal_directory, normal_file,
};
use crate::tools::tool;

/// A folder of a store. The paths of the model start here, and cannot leave it.
#[derive(Clone)]
pub(super) struct Workspace {
    store: Arc<dyn FileStore>,
    /// An empty one is the whole store.
    folder: Arc<str>,
}

/// The input of the tool `read_lines`.
#[derive(Deserialize)]
struct ReadLines {
    file_name: String,
    start_line: i64,
    #[serde(default)]
    end_line: Option<i64>,
}

/// The input of the tool `ls`.
#[derive(Deserialize)]
struct List {
    #[serde(default)]
    directory: Option<String>,
    #[serde(default)]
    glob_pattern: Option<String>,
}

/// The input of the tool `grep`.
#[derive(Deserialize)]
struct Search {
    regex_pattern: String,
    #[serde(default)]
    glob_pattern: Option<String>,
    #[serde(default)]
    directory: Option<String>,
}

/// The input of the tool `write`.
#[derive(Deserialize)]
struct Write {
    file_name: String,
    content: String,
    #[serde(default)]
    overwrite: bool,
}

impl Workspace {
    pub(super) fn new(store: Arc<dyn FileStore>, folder: String) -> Self {
        let folder = folder.into();
        Self { store, folder }
    }

    /// The place of a file in the store. The path is checked first, so a `..` cannot remove the folder.
    fn path(&self, name: &str) -> FileResult<String> {
        Ok(join(&self.folder, &normal_file(name)?))
    }

    async fn text_of(&self, name: &str) -> FileResult<Option<String>> {
        self.store.read(&self.path(name)?).await
    }

    async fn read(self, input: Name) -> String {
        let text = self.text_of(&input.file_name).await;
        read_answer(&input.file_name, text)
    }

    async fn read_lines(self, input: ReadLines) -> String {
        let name = &input.file_name;
        let lines = self.text_of(name).await.and_then(|text| {
            let Some(text) = text else {
                return Ok(not_found(name));
            };
            let lines = line_range(&text, input.start_line, input.end_line)?;
            let mut answer = String::new();
            for (number, line) in (input.start_line..).zip(lines) {
                // Each line keeps its end, so nothing goes between them.
                let _ = write!(answer, "{number}\t{line}");
            }
            Ok(answer)
        });
        lines.unwrap_or_else(|error| format!("Could not read lines from file '{name}': {error}"))
    }

    async fn list(self, input: List) -> Result<Vec<Content>, ToolError> {
        let directory = input.directory.unwrap_or_default();
        let listed = async {
            let place = join(&self.folder, &normal_directory(&directory)?);
            self.store.list(&place).await
        };
        match listed.await {
            Ok(mut entries) => {
                let glob = Glob::new(input.glob_pattern.as_deref());
                entries.retain(|entry| files::takes(glob.as_ref(), &entry.name));
                Json(entries).into_tool_output()
            }
            Err(error) => {
                format!("Could not list directory '{directory}': {error}").into_tool_output()
            }
        }
    }

    async fn search(self, input: Search) -> Result<Vec<Content>, ToolError> {
        search_answer("files", self.find(input).await)
    }

    async fn find(&self, input: Search) -> FileResult<Vec<FileSearchResult>> {
        let directory = normal_directory(input.directory.as_deref().unwrap_or_default())?;
        let place = join(&self.folder, &directory);
        let mut query = FileQuery::new(place, input.regex_pattern).recursive();
        query.glob = input.glob_pattern;
        let mut results = self.store.search(&query).await?;
        for result in &mut results {
            // So the model can use the name for the other tools.
            result.file_name = join(&directory, &result.file_name);
        }
        Ok(results)
    }

    async fn write(self, input: Write) -> String {
        let name = &input.file_name;
        let mode = if input.overwrite {
            WriteMode::Replace
        } else {
            WriteMode::CreateNew
        };
        let content = input.content;
        let written = async {
            let path = self.path(name)?;
            let (store, file) = (Arc::clone(&self.store), path.clone());
            let write = async move { store.write(&file, &content, mode).await };
            change_file(&self.store, &path, write).await
        };
        match written.await {
            Ok(()) => format!("File '{name}' written."),
            Err(FileError::ParentIsFile(_)) => format!(
                "Could not write file '{name}': a parent path is already a file. Choose a different path."
            ),
            Err(FileError::IsDirectory(_)) => format!(
                "Could not write file '{name}': this path is already a directory. Choose a different file name."
            ),
            Err(FileError::AlreadyExists(_)) => format!(
                "File '{name}' already exists. To replace it, write again with overwrite set to true."
            ),
            Err(error) => format!("Could not write file '{name}': {error}"),
        }
    }

    async fn delete(self, input: Name) -> String {
        let deleted = async {
            let path = self.path(&input.file_name)?;
            let (store, file) = (Arc::clone(&self.store), path.clone());
            let delete = async move { store.delete(&file).await };
            change_file(&self.store, &path, delete).await
        };
        delete_answer(&input.file_name, deleted.await)
    }

    async fn replace(self, input: Replace) -> String {
        let path = self.path(&input.file_name).map(Some);
        input.run(&self.store, path).await
    }

    async fn replace_lines(self, input: ReplaceLines) -> String {
        let path = self.path(&input.file_name).map(Some);
        input.run(&self.store, path).await
    }

    pub(super) fn read_tools(&self, prefix: &str) -> [Tool; 4] {
        let name = |tool: &str| format!("{prefix}file_access_{tool}");
        let lines = schemas::read_lines();
        [
            tool(self, name("read"), texts::READ, schemas::read(), Self::read),
            tool(
                self,
                name("read_lines"),
                texts::READ_LINES,
                lines,
                Self::read_lines,
            ),
            tool(self, name("ls"), texts::LS, schemas::list(), Self::list),
            tool(
                self,
                name("grep"),
                texts::GREP,
                schemas::search(),
                Self::search,
            ),
        ]
    }

    pub(super) fn write_tools(&self, prefix: &str) -> [Tool; 4] {
        let name = |tool: &str| format!("{prefix}file_access_{tool}");
        [
            tool(
                self,
                name("write"),
                texts::WRITE,
                schemas::write(),
                Self::write,
            ),
            tool(
                self,
                name("delete"),
                texts::DELETE,
                schemas::delete(),
                Self::delete,
            ),
            tool(
                self,
                name("replace"),
                texts::REPLACE,
                schemas::replace(),
                Self::replace,
            ),
            tool(
                self,
                name("replace_lines"),
                texts::REPLACE_LINES,
                schemas::replace_lines(),
                Self::replace_lines,
            ),
        ]
    }
}
