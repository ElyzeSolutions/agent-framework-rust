//! The parts that file access and file memory have in common: inputs of the tools, and answers for the model.
//!
//! What a model can correct is a text that says how. Only a wrong pattern is an error of its arguments.

use std::sync::Arc;

use agent_framework_core::types::Content;
use agent_framework_core::{ArgumentError, IntoToolOutput, Json, ToolError};
use serde::Deserialize;

use super::edit::change_file;
use super::error::{FileError, FileResult};
use super::lines::{LineEdit, replace_lines, replace_text};
use super::search::FileSearchResult;
use super::{FileStore, WriteMode};

/// The input of the tools that need only a name.
#[derive(Deserialize)]
pub(crate) struct Name {
    pub(crate) file_name: String,
}

/// The input of the tools that replace a text.
#[derive(Deserialize)]
pub(crate) struct Replace {
    pub(crate) file_name: String,
    old_string: String,
    new_string: String,
    #[serde(default)]
    replace_all: bool,
}

/// The input of the tools that replace lines.
#[derive(Deserialize)]
pub(crate) struct ReplaceLines {
    pub(crate) file_name: String,
    edits: Vec<LineEdit>,
}

/// The file is not there.
pub(crate) fn not_found(name: &str) -> String {
    format!("File '{name}' not found.")
}

pub(crate) fn read_answer(name: &str, text: FileResult<Option<String>>) -> String {
    match text {
        Ok(text) => text.unwrap_or_else(|| not_found(name)),
        Err(error) => format!("Could not read file '{name}': {error}"),
    }
}

pub(crate) fn delete_answer(name: &str, deleted: FileResult<bool>) -> String {
    match deleted {
        Ok(true) => format!("File '{name}' deleted."),
        Ok(false) => not_found(name),
        Err(error) => format!("Could not delete file '{name}': {error}"),
    }
}

/// The answer of a search.
pub(crate) fn search_answer(
    what: &str,
    found: FileResult<Vec<FileSearchResult>>,
) -> Result<Vec<Content>, ToolError> {
    match found {
        Ok(found) => Json(found).into_tool_output(),
        Err(FileError::InvalidPattern(detail)) => {
            let rule = "is not a valid regular expression";
            Err(ArgumentError::new("regex_pattern", rule, detail).into())
        }
        Err(error) => format!("Could not search {what}: {error}").into_tool_output(),
    }
}

impl Replace {
    /// Changes the file at `path`, and says what happened. Without a path the model asked for a file that cannot be there.
    pub(crate) async fn run(
        self,
        store: &Arc<dyn FileStore>,
        path: FileResult<Option<String>>,
    ) -> String {
        let (old, new) = (self.old_string, self.new_string);
        let edit = move |text: &str| replace_text(text, &old, &new, self.replace_all);
        let name = self.file_name;
        match edit_file(store, path, edit).await {
            Ok(Some(count)) => format!("Replaced {count} occurrence(s) in '{name}'."),
            Ok(None) => not_found(&name),
            Err(error) => format!("Could not replace in file '{name}': {error}"),
        }
    }
}

impl ReplaceLines {
    /// Changes the file at `path`, and says what happened. Without a path the model asked for a file that cannot be there.
    pub(crate) async fn run(
        self,
        store: &Arc<dyn FileStore>,
        path: FileResult<Option<String>>,
    ) -> String {
        let edits = self.edits;
        let edit = move |text: &str| Ok((replace_lines(text, &edits)?, edits.len()));
        let name = self.file_name;
        match edit_file(store, path, edit).await {
            Ok(Some(count)) => format!("Replaced {count} line(s) in '{name}'."),
            Ok(None) => not_found(&name),
            Err(error) => format!("Could not edit file '{name}': {error}"),
        }
    }
}

/// Reads, changes and writes a file while nobody else changes it. A missing file is `None`, else it is the number of changes.
async fn edit_file(
    store: &Arc<dyn FileStore>,
    path: FileResult<Option<String>>,
    edit: impl FnOnce(&str) -> FileResult<(String, usize)> + Send + 'static,
) -> FileResult<Option<usize>> {
    let Some(path) = path? else {
        return Ok(None);
    };
    let (files, file) = (Arc::clone(store), path.clone());
    let work = async move {
        let Some(text) = files.read(&file).await? else {
            return Ok(None);
        };
        let (text, count) = edit(&text)?;
        files.write(&file, &text, WriteMode::Replace).await?;
        Ok(Some(count))
    };
    change_file(store, &path, work).await
}
