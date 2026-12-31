//! Stores for the tests of files.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use agent_framework_core::BoxFuture;
use agent_framework_harness::files::{
    EntryKind, FileEntry, FileError, FileQuery, FileStore, WriteMode,
};

/// A store as a shared one.
pub fn shared<S: FileStore + 'static>(store: &Arc<S>) -> Arc<dyn FileStore> {
    Arc::<S>::clone(store)
}

async fn names(store: &dyn FileStore, directory: &str, kind: EntryKind) -> Vec<String> {
    let entries = store.list(directory).await.unwrap().into_iter();
    let entries = entries.filter(|entry| entry.kind == kind);
    entries.map(|entry| entry.name).collect()
}

/// The names of the files in a directory.
pub async fn files(store: &dyn FileStore, directory: &str) -> Vec<String> {
    names(store, directory, EntryKind::File).await
}

/// The names of the directories in a directory.
pub async fn directories(store: &dyn FileStore, directory: &str) -> Vec<String> {
    names(store, directory, EntryKind::Directory).await
}

pub async fn write(store: &dyn FileStore, path: &str, text: &str) {
    store.write(path, text, WriteMode::Replace).await.unwrap();
}

/// The text of a file that must be there.
pub async fn text(store: &dyn FileStore, path: &str) -> String {
    store.read(path).await.unwrap().unwrap()
}

/// The names of the files that a search finds.
pub async fn found(store: &dyn FileStore, query: FileQuery) -> Vec<String> {
    let results = store.search(&query).await.unwrap().into_iter();
    let mut names: Vec<_> = results.map(|result| result.file_name).collect();
    names.sort_unstable();
    names
}

/// The store refuses it, and the text has these words.
#[track_caller]
pub fn refused<T>(result: Result<T, FileError>, words: &str) {
    match result {
        Err(FileError::Refused(text)) => assert!(text.contains(words), "{text}"),
        Err(other) => panic!("It failed in another way: {other:?}"),
        Ok(_) => panic!("The store did not refuse it."),
    }
}

/// Makes a link. Without the right for it the answer is `false`, and the test proves nothing.
pub fn link(target: &Path, link: &Path) -> bool {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    {
        use std::os::windows::fs::{symlink_dir, symlink_file};

        let make = if target.is_dir() {
            symlink_dir(target, link)
        } else {
            symlink_file(target, link)
        };
        if make.is_err() {
            return false;
        }
    }
    true
}

/// A call to a store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Call {
    Write,
    Read,
    Delete,
    List,
}

type Hook = dyn Fn(Call, String) -> BoxFuture<'static, Result<(), FileError>> + Send + Sync;

/// A store that asks a function before each call. The function can wait, or fail.
pub struct Changed {
    inner: Arc<dyn FileStore>,
    before: Box<Hook>,
    /// Lets other tasks run between a read and its answer.
    is_slow: bool,
}

impl Changed {
    pub fn asking<F>(
        inner: Arc<dyn FileStore>,
        before: impl Fn(Call, String) -> F + Send + Sync + 'static,
    ) -> Arc<dyn FileStore>
    where
        F: Future<Output = Result<(), FileError>> + Send + 'static,
    {
        Arc::new(Self {
            inner,
            before: Box::new(move |call, path| Box::pin(before(call, path))),
            is_slow: false,
        })
    }

    /// A store that lets other tasks run between a read and its answer.
    pub fn slow(inner: Arc<dyn FileStore>) -> Arc<dyn FileStore> {
        Arc::new(Self {
            inner,
            before: Box::new(|_, _| Box::pin(async { Ok(()) })),
            is_slow: true,
        })
    }

    async fn ask(&self, call: Call, path: &str) -> Result<(), FileError> {
        (self.before)(call, path.to_owned()).await
    }
}

impl FileStore for Changed {
    fn write<'a>(
        &'a self,
        path: &'a str,
        text: &'a str,
        mode: WriteMode,
    ) -> BoxFuture<'a, Result<(), FileError>> {
        Box::pin(async move {
            self.ask(Call::Write, path).await?;
            self.inner.write(path, text, mode).await
        })
    }

    fn read<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<Option<String>, FileError>> {
        Box::pin(async move {
            self.ask(Call::Read, path).await?;
            let text = self.inner.read(path).await;
            if self.is_slow {
                tokio::task::yield_now().await;
            }
            text
        })
    }

    fn delete<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<bool, FileError>> {
        Box::pin(async move {
            self.ask(Call::Delete, path).await?;
            self.inner.delete(path).await
        })
    }

    fn list<'a>(&'a self, directory: &'a str) -> BoxFuture<'a, Result<Vec<FileEntry>, FileError>> {
        Box::pin(async move {
            self.ask(Call::List, directory).await?;
            self.inner.list(directory).await
        })
    }

    fn has_file<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<bool, FileError>> {
        self.inner.has_file(path)
    }

    fn create_directory<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<(), FileError>> {
        self.inner.create_directory(path)
    }
}

/// A store with only the methods that it must have. It does not check paths.
#[derive(Default)]
pub struct PlainStore(Mutex<BTreeMap<String, String>>);

impl PlainStore {
    fn with<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut BTreeMap<String, String>) -> T,
    ) -> BoxFuture<'static, Result<T, FileError>> {
        let value = work(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner));
        Box::pin(std::future::ready(Ok(value)))
    }

    /// All files.
    pub fn all(&self) -> Vec<(String, String)> {
        let files = self.0.lock().unwrap();
        files
            .iter()
            .map(|(path, text)| (path.clone(), text.clone()))
            .collect()
    }
}

impl FileStore for PlainStore {
    fn write<'a>(
        &'a self,
        path: &'a str,
        text: &'a str,
        _: WriteMode,
    ) -> BoxFuture<'a, Result<(), FileError>> {
        self.with(|files| drop(files.insert(path.to_owned(), text.to_owned())))
    }

    fn read<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<Option<String>, FileError>> {
        self.with(|files| files.get(path).cloned())
    }

    fn delete<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<bool, FileError>> {
        self.with(|files| files.remove(path).is_some())
    }

    fn list<'a>(&'a self, directory: &'a str) -> BoxFuture<'a, Result<Vec<FileEntry>, FileError>> {
        let start = match directory {
            "" => String::new(),
            directory => format!("{directory}/"),
        };
        self.with(|files| {
            let below = files.keys().filter_map(|path| path.strip_prefix(&start));
            let entries = below.map(|path| match path.split_once('/') {
                Some((name, _)) => FileEntry::directory(name),
                None => FileEntry::file(path),
            });
            let mut entries: Vec<_> = entries.collect();
            entries.dedup();
            entries
        })
    }

    fn has_file<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<bool, FileError>> {
        self.with(|files| files.contains_key(path))
    }

    fn create_directory<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<(), FileError>> {
        self.with(|_| ())
    }
}
