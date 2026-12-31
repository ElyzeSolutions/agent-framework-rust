//! The tools for the notes in one folder.

use std::sync::Arc;

use agent_framework_core::types::Content;
use agent_framework_core::{IntoToolOutput, Json, Tool, ToolError};
use serde::{Deserialize, Serialize};

use super::names::{INDEX, description_of, is_internal};
use super::{schemas, texts};
use crate::files::answers::{
    Name, Replace, ReplaceLines, delete_answer, read_answer, search_answer,
};
use crate::files::{
    self, EntryKind, FileError, FileQuery, FileResult, FileStore, Glob, WriteMode, change, join,
    normal_file,
};
use crate::tools::tool;

/// The most notes in the list for the model.
const LONGEST_INDEX: usize = 50;

/// The notes of one session or scope.
#[derive(Clone)]
pub(super) struct Notes {
    store: Arc<dyn FileStore>,
    folder: Arc<str>,
}

/// The input of the tool `write`.
#[derive(Deserialize)]
struct Write {
    file_name: String,
    content: String,
    #[serde(default)]
    description: Option<String>,
}

/// The input of the tool `ls`.
#[derive(Deserialize)]
struct List {
    #[serde(default)]
    glob_pattern: Option<String>,
}

/// The input of the tool `grep`.
#[derive(Deserialize)]
struct Search {
    regex_pattern: String,
    #[serde(default)]
    glob_pattern: Option<String>,
}

#[derive(Serialize)]
struct Note {
    name: String,
    #[serde(rename = "type")]
    kind: EntryKind,
    description: Option<String>,
}

/// A name that a model asked for.
enum Place {
    /// A note, or another file in the folder.
    Here(String),
    /// A name with a folder. No tool shows such files, so nobody would find it again.
    Below,
}

fn place(name: &str) -> FileResult<Place> {
    let name = normal_file(name)?;
    let is_below = name.contains('/');
    Ok(if is_below {
        Place::Below
    } else {
        Place::Here(name)
    })
}

impl Notes {
    pub(super) fn new(store: Arc<dyn FileStore>, folder: String) -> Self {
        let folder = folder.into();
        Self { store, folder }
    }

    fn path(&self, name: &str) -> String {
        join(&self.folder, name)
    }

    /// The list of the notes, as it was written with the last change.
    pub(super) async fn index(&self) -> FileResult<Option<String>> {
        self.store.read(&self.path(INDEX)).await
    }

    /// Changes files while nobody else changes the folder. It is the whole folder, because each change writes the list again.
    async fn change<T: Send + 'static, F>(
        &self,
        work: impl FnOnce(Self) -> F + Send + 'static,
    ) -> FileResult<T>
    where
        F: Future<Output = FileResult<T>> + Send + 'static,
    {
        change(&self.store, &self.folder, work(self.clone())).await
    }

    async fn write_index(&self) -> FileResult<()> {
        let entries = self.store.list(&self.folder).await?.into_iter();
        let files = entries.filter(|entry| entry.kind == EntryKind::File);
        let names = files.map(|entry| entry.name);
        let mut names: Vec<_> = names.filter(|name| !is_internal(name)).collect();
        names.sort_by_cached_key(|name| name.to_lowercase());
        let mut text = "# Memory Index\n\n".to_owned();
        for name in names.iter().take(LONGEST_INDEX) {
            let path = self.path(&description_of(name));
            let description = self.store.read(&path).await?;
            let line = match description.as_deref().map(str::trim) {
                None | Some("") => format!("- **{name}**\n"),
                Some(description) => format!("- **{name}**: {description}\n"),
            };
            text.push_str(&line);
        }
        let path = self.path(INDEX);
        self.store.write(&path, &text, WriteMode::Replace).await
    }

    async fn write(self, input: Write) -> String {
        let name = &input.file_name;
        let refused = |why: &str| format!("Could not write file '{name}': {why}");
        let file = match place(name) {
            Ok(Place::Here(file)) if is_internal(&file) => return refused(RESERVED),
            Ok(Place::Here(file)) => file,
            Ok(Place::Below) => {
                return refused(
                    "memory files must not be written into a subdirectory. Please choose a flat file name without path \
                     separators.",
                );
            }
            Err(error) => return refused(&error.to_string()),
        };
        let description = input.description.filter(|text| !text.trim().is_empty());
        let has_description = description.is_some();
        let content = input.content;
        let write = move |notes: Self| async move {
            let (store, replace) = (&notes.store, WriteMode::Replace);
            store.write(&notes.path(&file), &content, replace).await?;
            let path = notes.path(&description_of(&file));
            match description {
                Some(text) => store.write(&path, &text, replace).await?,
                None => drop(store.delete(&path).await?),
            }
            notes.write_index().await
        };
        match self.change(write).await {
            Ok(()) if has_description => format!("File '{name}' written with description."),
            Ok(()) => format!("File '{name}' written."),
            Err(error) => refused(&error.to_string()),
        }
    }

    async fn read(self, input: Name) -> String {
        let text = match place(&input.file_name) {
            Ok(Place::Here(file)) => self.store.read(&self.path(&file)).await,
            Ok(Place::Below) => Ok(None),
            Err(error) => Err(error),
        };
        read_answer(&input.file_name, text)
    }

    async fn delete(self, input: Name) -> String {
        let deleted = match place(&input.file_name) {
            Ok(Place::Here(file)) => {
                let delete = move |notes: Self| async move {
                    let deleted = notes.store.delete(&notes.path(&file)).await?;
                    let description = notes.path(&description_of(&file));
                    notes.store.delete(&description).await?;
                    notes.write_index().await?;
                    Ok(deleted)
                };
                self.change(delete).await
            }
            Ok(Place::Below) => Ok(false),
            Err(error) => Err(error),
        };
        delete_answer(&input.file_name, deleted)
    }

    async fn list(self, input: List) -> Result<Vec<Content>, ToolError> {
        match self.notes(input.glob_pattern.as_deref()).await {
            Ok(notes) => Json(notes).into_tool_output(),
            Err(error) => format!("Could not list memory files: {error}").into_tool_output(),
        }
    }

    async fn notes(&self, glob: Option<&str>) -> FileResult<Vec<Note>> {
        let glob = Glob::new(glob);
        let entries = self.store.list(&self.folder).await?;
        let mut notes = Vec::new();
        for entry in entries {
            let is_note = entry.kind == EntryKind::File && !is_internal(&entry.name);
            if is_note && files::takes(glob.as_ref(), &entry.name) {
                let path = self.path(&description_of(&entry.name));
                notes.push(Note {
                    description: self.store.read(&path).await?,
                    name: entry.name,
                    kind: entry.kind,
                });
            }
        }
        Ok(notes)
    }

    async fn search(self, input: Search) -> Result<Vec<Content>, ToolError> {
        let mut query = FileQuery::new(&*self.folder, input.regex_pattern);
        query.glob = input.glob_pattern;
        let found = self.store.search(&query).await;
        let notes = found.map(|mut results| {
            results.retain(|result| !is_internal(&result.file_name));
            results
        });
        search_answer("memory files", notes)
    }

    /// The path of a note that a tool can change.
    fn note(&self, name: &str) -> FileResult<Option<String>> {
        match place(name)? {
            Place::Below => Ok(None),
            Place::Here(file) if is_internal(&file) => Err(FileError::refused(RESERVED)),
            Place::Here(file) => Ok(Some(self.path(&file))),
        }
    }

    async fn replace(self, input: Replace) -> String {
        let path = self.note(&input.file_name);
        input.run(&self.store, path).await
    }

    async fn replace_lines(self, input: ReplaceLines) -> String {
        let path = self.note(&input.file_name);
        input.run(&self.store, path).await
    }

    pub(super) fn tools(&self) -> [Tool; 7] {
        [
            tool(
                self,
                "file_memory_write",
                texts::WRITE,
                schemas::write(),
                Self::write,
            ),
            tool(
                self,
                "file_memory_read",
                texts::READ,
                schemas::read(),
                Self::read,
            ),
            tool(
                self,
                "file_memory_delete",
                texts::DELETE,
                schemas::delete(),
                Self::delete,
            ),
            tool(
                self,
                "file_memory_ls",
                texts::LS,
                schemas::list(),
                Self::list,
            ),
            tool(
                self,
                "file_memory_grep",
                texts::GREP,
                schemas::search(),
                Self::search,
            ),
            tool(
                self,
                "file_memory_replace",
                texts::REPLACE,
                schemas::replace(),
                Self::replace,
            ),
            tool(
                self,
                "file_memory_replace_lines",
                texts::REPLACE_LINES,
                schemas::replace_lines(),
                Self::replace_lines,
            ),
        ]
    }
}

const RESERVED: &str =
    "the file name is reserved for internal use. Please choose a different file name.";
