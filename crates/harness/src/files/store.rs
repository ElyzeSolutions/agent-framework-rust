//! The border between a provider and the place of the files.

use std::sync::Arc;

use agent_framework_core::BoxFuture;
use serde::{Deserialize, Serialize};

use super::error::{FileError, FileResult};
use super::glob;
use super::path::join;
use super::search::{self, FileQuery, FileSearchResult};

/// What to do when the file exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum WriteMode {
    /// Replaces it.
    Replace,
    /// Gives [`FileError::AlreadyExists`]. The check and the write are one step.
    CreateNew,
}

/// A file or a directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum EntryKind {
    /// A file.
    File,
    /// A directory.
    Directory,
}

/// One name in a directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct FileEntry {
    /// The name, without the path of the directory.
    pub name: String,
    /// What it is.
    #[serde(rename = "type")]
    pub kind: EntryKind,
}

impl FileEntry {
    /// An entry for a file.
    pub fn file(name: impl Into<String>) -> Self {
        let kind = EntryKind::File;
        Self {
            name: name.into(),
            kind,
        }
    }

    /// An entry for a directory.
    pub fn directory(name: impl Into<String>) -> Self {
        let kind = EntryKind::Directory;
        Self {
            name: name.into(),
            kind,
        }
    }
}

/// Keeps text files.
///
/// Paths are relative and have `/` between the parts. A store checks each path with [`normal_file`](super::normal_file) or
/// [`normal_directory`](super::normal_directory), and never lets one leave its root. A name that a list or a search gives must lead to
/// the same file when a caller reads, writes or deletes it.
///
/// The methods without a body are enough: a search works then too. A store with an index implements
/// [`find_candidates`](Self::find_candidates), so that a search reads fewer files.
pub trait FileStore: Send + Sync {
    /// Writes a file, and makes the directories of its path. A reader sees the old text or the new one, never a part.
    fn write<'a>(
        &'a self,
        path: &'a str,
        text: &'a str,
        mode: WriteMode,
    ) -> BoxFuture<'a, Result<(), FileError>>;

    /// Reads a file. A missing file is `None`.
    fn read<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<Option<String>, FileError>>;

    /// Removes a file, and never a directory. The answer says whether this call removed it.
    fn delete<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<bool, FileError>>;

    /// The names in a directory: first the directories, then the files. A missing directory is empty.
    fn list<'a>(&'a self, directory: &'a str) -> BoxFuture<'a, Result<Vec<FileEntry>, FileError>>;

    /// True when the path is a file.
    fn has_file<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<bool, FileError>>;

    /// Makes a directory and the ones before it. It is no error when it exists.
    fn create_directory<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<(), FileError>>;

    /// Removes an empty directory. The answer says whether this call removed it. The root stays always.
    fn delete_directory<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<bool, FileError>> {
        let _ = path;
        Box::pin(std::future::ready(Ok(false)))
    }

    /// The files that a search must read, with paths relative to the directory of the query.
    ///
    /// Too many files are fine: the search checks each one again. A missing file is a lost match. So an index that is not sure must
    /// name the file. Patterns do not see the difference between small and large letters.
    fn find_candidates<'a>(
        &'a self,
        query: &'a FileQuery,
    ) -> BoxFuture<'a, Result<Vec<String>, FileError>> {
        Box::pin(walk(self, query))
    }

    /// Finds lines in files. The names in the answer are relative to the directory of the query.
    ///
    /// A store with a search of its own must count the lines as [`split_lines`](super::split_lines) does, or an edit changes the
    /// wrong line. [`SearchPattern::scan`](super::SearchPattern::scan) does it.
    fn search<'a>(
        &'a self,
        query: &'a FileQuery,
    ) -> BoxFuture<'a, Result<Vec<FileSearchResult>, FileError>> {
        Box::pin(search::run(self, query))
    }

    /// The name of the place, for example its folder. Two stores with the same name are the same place, so changes of the model to
    /// one directory go one after the other. Without a name each store is a place of its own.
    fn place(&self) -> Option<String> {
        None
    }
}

/// Walks through the directories, because there is no index.
async fn walk<S: FileStore + ?Sized>(store: &S, query: &FileQuery) -> FileResult<Vec<String>> {
    let glob = query.glob();
    let mut names = Vec::new();
    let mut directories = vec![String::new()];
    while let Some(directory) = directories.pop() {
        for entry in store.list(&join(&query.directory, &directory)).await? {
            let path = join(&directory, &entry.name);
            match entry.kind {
                EntryKind::Directory if query.is_recursive => directories.push(path),
                EntryKind::File if glob::takes(glob.as_ref(), &path) => names.push(path),
                _ => (),
            }
        }
    }
    Ok(names)
}

/// What makes two stores the same place.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Place {
    Named(String),
    Address(usize),
}

impl Place {
    pub(super) fn of(store: &Arc<dyn FileStore>) -> Self {
        let address = Arc::as_ptr(store).cast::<()>().addr();
        store.place().map_or(Self::Address(address), Self::Named)
    }
}
