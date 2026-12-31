//! Files in a folder.

mod actions;
#[cfg(not(unix))]
mod other;
mod root;
#[cfg(unix)]
mod unix;

use std::io;
use std::path::Path;
use std::sync::Arc;

use agent_framework_core::BoxFuture;

use super::error::{FileError, FileResult};
use super::path::{normal_directory, normal_file};
use super::search::{FileQuery, away};
use super::{FileEntry, FileStore, WriteMode};
#[cfg(not(unix))]
use other::{Folder, is_link};
#[cfg(unix)]
use unix::{Folder, is_link};

/// What a name stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    File,
    Directory,
    Link,
    /// For example a pipe or a device.
    Other,
}

/// Keeps files in a folder of the disk.
///
/// The folder is made with the first file, not with the store. No path leaves it: `..`, absolute paths and links are errors, also
/// links to a place inside of it. On Unix that holds when another program changes the folders at the same time. On Windows it holds
/// for all links that are there when the call starts.
///
/// A write is one step: a reader sees the old text or the new one. For that the text goes into a file `.~af-….tmp` first, and lists
/// do not show it.
#[derive(Debug, Clone)]
pub struct DiskFileStore {
    root: Arc<Path>,
}

impl DiskFileStore {
    /// A store in a folder. The folder can be missing.
    ///
    /// # Errors
    ///
    /// The path is empty, or it is relative and the program has no working directory.
    pub fn new(root: impl AsRef<Path>) -> Result<Self, FileError> {
        let root = root.as_ref();
        if root.to_string_lossy().trim().is_empty() {
            return Err(FileError::refused(
                "root_directory must not be empty or whitespace-only.",
            ));
        }
        let root = root::resolve(root)?;
        Ok(Self { root: root.into() })
    }

    /// The folder, as a full path without links.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Runs work with the root on a thread that can wait.
    fn run<'a, T: Send + 'static>(
        &self,
        path: FileResult<String>,
        work: impl FnOnce(&Path, &str) -> FileResult<T> + Send + 'static,
    ) -> BoxFuture<'a, FileResult<T>> {
        let root = Arc::clone(&self.root);
        Box::pin(async move {
            let path = path?;
            away(move || work(&root, &path)).await
        })
    }
}

impl FileStore for DiskFileStore {
    fn write<'a>(
        &'a self,
        path: &'a str,
        text: &'a str,
        mode: WriteMode,
    ) -> BoxFuture<'a, FileResult<()>> {
        let text = text.to_owned();
        self.run(normal_file(path), move |root, path| {
            actions::write(root, path, &text, mode)
        })
    }

    fn read<'a>(&'a self, path: &'a str) -> BoxFuture<'a, FileResult<Option<String>>> {
        self.run(normal_file(path), actions::read)
    }

    fn delete<'a>(&'a self, path: &'a str) -> BoxFuture<'a, FileResult<bool>> {
        self.run(normal_file(path), actions::delete)
    }

    fn list<'a>(&'a self, directory: &'a str) -> BoxFuture<'a, FileResult<Vec<FileEntry>>> {
        self.run(normal_directory(directory), actions::list)
    }

    fn has_file<'a>(&'a self, path: &'a str) -> BoxFuture<'a, FileResult<bool>> {
        self.run(normal_file(path), actions::has_file)
    }

    fn create_directory<'a>(&'a self, path: &'a str) -> BoxFuture<'a, FileResult<()>> {
        self.run(normal_directory(path), actions::create_directory)
    }

    fn delete_directory<'a>(&'a self, path: &'a str) -> BoxFuture<'a, FileResult<bool>> {
        self.run(normal_directory(path), actions::delete_directory)
    }

    fn find_candidates<'a>(
        &'a self,
        query: &'a FileQuery,
    ) -> BoxFuture<'a, FileResult<Vec<String>>> {
        let query = query.clone();
        self.run(normal_directory(&query.directory), move |root, path| {
            actions::find(root, path, &query)
        })
    }

    fn place(&self) -> Option<String> {
        Some(format!("disk:{}", self.root.display()))
    }
}

/// Moves a file to a name that must be free, on systems that cannot do it in one step.
///
/// An empty file keeps the name. So of two callers only one gets it, but a reader can see the empty file for a moment.
fn rename_reserved(folder: &Folder, from: &str, to: &str) -> io::Result<()> {
    drop(folder.create(to)?);
    let moved = folder.rename(from, to);
    if moved.is_err() {
        // The first error says more than a second one.
        let _ = folder.remove(to);
    }
    moved
}
