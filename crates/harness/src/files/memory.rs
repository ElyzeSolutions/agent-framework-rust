//! Files in the memory of the process.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::fmt;
use std::future::ready;
use std::ops::Bound;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::BoxFuture;

use super::error::{FileError, FileResult};
use super::glob;
use super::path::{normal_directory, normal_file};
use super::search::FileQuery;
use super::{FileEntry, FileStore, WriteMode};

/// Keeps files in the memory of the process, for tests and for work that nobody needs later.
///
/// Small and large letters are the same, as on many disks. A name keeps the letters of its first use.
#[derive(Default)]
pub struct MemoryFileStore(Mutex<Tree>);

impl fmt::Debug for MemoryFileStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MemoryFileStore").finish_non_exhaustive()
    }
}

/// All paths with small letters. A directory of a file needs no entry of its own.
#[derive(Default)]
struct Tree {
    nodes: BTreeMap<String, Node>,
    /// The number of entries so far. It says which spelling of a directory was the first.
    count: u64,
}

struct Node {
    /// The path as somebody wrote it.
    shown: String,
    number: u64,
    /// The text of a file. A directory has none.
    text: Option<Arc<str>>,
}

impl Tree {
    fn is_file(&self, key: &str) -> bool {
        self.nodes.get(key).is_some_and(|node| node.text.is_some())
    }

    /// All entries below a directory, with their keys.
    fn below(&self, directory: &str) -> impl Iterator<Item = (&String, &Node)> {
        let start = match directory {
            "" => String::new(),
            directory => format!("{directory}/"),
        };
        let range = (Bound::Included(start.clone()), Bound::Unbounded);
        let entries = self.nodes.range(range);
        entries.take_while(move |(key, _)| key.starts_with(&start))
    }

    fn is_directory(&self, key: &str) -> bool {
        let is_made = self.nodes.get(key).is_some_and(|node| node.text.is_none());
        is_made || self.below(key).next().is_some()
    }

    /// The directory before the last part that is a file.
    fn file_before(&self, key: &str) -> bool {
        let ends = key.match_indices('/').map(|(place, _)| place);
        let mut before = ends.filter_map(|end| key.get(..end));
        before.any(|directory| self.is_file(directory))
    }

    fn insert(&mut self, key: String, shown: String, text: Option<Arc<str>>) {
        let number = self.count;
        match self.nodes.entry(key) {
            Entry::Occupied(mut entry) => {
                let node = entry.get_mut();
                node.shown = shown;
                node.text = text;
            }
            Entry::Vacant(entry) => {
                entry.insert(Node {
                    shown,
                    number,
                    text,
                });
                self.count += 1;
            }
        }
    }

    fn write(&mut self, path: &str, text: &str, mode: WriteMode) -> FileResult<()> {
        let key = path.to_lowercase();
        if self.file_before(&key) {
            return Err(FileError::ParentIsFile(path.to_owned()));
        }
        if self.is_directory(&key) {
            return Err(FileError::IsDirectory(path.to_owned()));
        }
        if mode == WriteMode::CreateNew && self.is_file(&key) {
            return Err(FileError::AlreadyExists(path.to_owned()));
        }
        self.insert(key, path.to_owned(), Some(text.into()));
        Ok(())
    }

    fn create_directory(&mut self, path: &str) -> FileResult<()> {
        let key = path.to_lowercase();
        if self.is_file(&key) || self.file_before(&key) {
            return Err(FileError::AlreadyExists(path.to_owned()));
        }
        // Each directory on the way gets an entry, so it stays when the last one goes away.
        let ends = path.match_indices('/').map(|(place, _)| place);
        for shown in ends.filter_map(|end| path.get(..end)).chain([path]) {
            let key = shown.to_lowercase();
            if !self.nodes.contains_key(&key) {
                self.insert(key, shown.to_owned(), None);
            }
        }
        Ok(())
    }

    fn delete_directory(&mut self, path: &str) -> bool {
        let key = path.to_lowercase();
        let is_made = self.nodes.get(&key).is_some_and(|node| node.text.is_none());
        let can_go = is_made && self.below(&key).next().is_none();
        can_go && self.nodes.remove(&key).is_some()
    }

    fn list(&self, directory: &str) -> Vec<FileEntry> {
        let depth = depth_of(directory);
        let mut directories: BTreeMap<String, (u64, &str)> = BTreeMap::new();
        let mut files = Vec::new();
        for (_, node) in self.below(&directory.to_lowercase()) {
            let mut parts = node.shown.split('/').skip(depth);
            let Some(name) = parts.next() else {
                continue;
            };
            if node.text.is_some() && parts.next().is_none() {
                files.push(FileEntry::file(name));
                continue;
            }
            let first = directories
                .entry(name.to_lowercase())
                .or_insert((node.number, name));
            *first = (*first).min((node.number, name));
        }
        let directories = directories.into_values();
        let directories = directories.map(|(_, name)| FileEntry::directory(name));
        directories.chain(files).collect()
    }

    fn find(&self, query: &FileQuery, directory: &str) -> Vec<String> {
        let glob = query.glob();
        let depth = depth_of(directory);
        let key = directory.to_lowercase();
        let files = self.below(&key).filter(|(_, node)| node.text.is_some());
        // A small letter can have another length than its large one. So the parts are counted, not the bytes.
        let names = files.map(|(_, node)| {
            let parts: Vec<_> = node.shown.split('/').skip(depth).collect();
            parts.join("/")
        });
        names
            .filter(|name| query.is_recursive || !name.contains('/'))
            .filter(|name| glob::takes(glob.as_ref(), name))
            .collect()
    }
}

/// The number of parts in a clean path.
fn depth_of(directory: &str) -> usize {
    match directory {
        "" => 0,
        directory => directory.split('/').count(),
    }
}

impl MemoryFileStore {
    /// An empty store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn tree(&self) -> MutexGuard<'_, Tree> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The lock is short, so nothing here waits.
fn done<'a, T: Send + 'a>(value: FileResult<T>) -> BoxFuture<'a, FileResult<T>> {
    Box::pin(ready(value))
}

impl FileStore for MemoryFileStore {
    fn write<'a>(
        &'a self,
        path: &'a str,
        text: &'a str,
        mode: WriteMode,
    ) -> BoxFuture<'a, FileResult<()>> {
        done(normal_file(path).and_then(|path| self.tree().write(&path, text, mode)))
    }

    fn read<'a>(&'a self, path: &'a str) -> BoxFuture<'a, FileResult<Option<String>>> {
        done(normal_file(path).map(|path| {
            let tree = self.tree();
            let node = tree.nodes.get(&path.to_lowercase());
            let text = node.and_then(|node| node.text.as_deref());
            text.map(str::to_owned)
        }))
    }

    fn delete<'a>(&'a self, path: &'a str) -> BoxFuture<'a, FileResult<bool>> {
        done(normal_file(path).map(|path| {
            let key = path.to_lowercase();
            let mut tree = self.tree();
            tree.is_file(&key) && tree.nodes.remove(&key).is_some()
        }))
    }

    fn list<'a>(&'a self, directory: &'a str) -> BoxFuture<'a, FileResult<Vec<FileEntry>>> {
        done(normal_directory(directory).map(|directory| self.tree().list(&directory)))
    }

    fn has_file<'a>(&'a self, path: &'a str) -> BoxFuture<'a, FileResult<bool>> {
        done(normal_file(path).map(|path| self.tree().is_file(&path.to_lowercase())))
    }

    fn create_directory<'a>(&'a self, path: &'a str) -> BoxFuture<'a, FileResult<()>> {
        done(normal_directory(path).and_then(|path| match &*path {
            "" => Ok(()),
            path => self.tree().create_directory(path),
        }))
    }

    fn delete_directory<'a>(&'a self, path: &'a str) -> BoxFuture<'a, FileResult<bool>> {
        done(normal_directory(path).map(|path| self.tree().delete_directory(&path)))
    }

    fn find_candidates<'a>(
        &'a self,
        query: &'a FileQuery,
    ) -> BoxFuture<'a, FileResult<Vec<String>>> {
        let directory = normal_directory(&query.directory);
        done(directory.map(|directory| self.tree().find(query, &directory)))
    }
}
