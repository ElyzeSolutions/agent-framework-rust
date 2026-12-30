//! The history in files.

use std::fs;
use std::io::ErrorKind as IoKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, Message, Result};
use agent_framework_core::{BoxFuture, HistoryStore, Session};

use super::{is_excluded, lines};
use crate::files::{exclusively, failed, safe_name};

/// Keeps the messages of each session in one file, one line of JSON for each message.
///
/// The files are the ones of `FileHistoryProvider` in the Python version, and both versions can use one folder. The text is readable
/// for everybody who can read the folder. Tasks of one process never mix their lines; two processes need a lock of the program.
#[derive(Debug, Clone)]
pub struct FileHistory {
    id: String,
    folder: Arc<Path>,
    skip_excluded: bool,
}

impl FileHistory {
    /// Uses a folder, and makes it when it is missing.
    ///
    /// # Errors
    ///
    /// The folder cannot be made or read.
    pub fn new(folder: impl AsRef<Path>) -> Result<Self> {
        let folder = folder.as_ref();
        let real = fs::create_dir_all(folder).and_then(|()| folder.canonicalize());
        let real = real.map_err(|error| failed("make the folder", folder, error))?;
        Ok(Self {
            id: "file_history".to_owned(),
            folder: real.into(),
            skip_excluded: false,
        })
    }

    /// Sets the id of the store in an agent. An agent with two of them needs two ids.
    #[must_use]
    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = id.into();
        self
    }

    /// Does not load messages that compaction took out. They stay in the file.
    #[must_use]
    pub fn skip_excluded(mut self) -> Self {
        self.skip_excluded = true;
        self
    }

    /// The file of the session with this id.
    #[must_use]
    pub fn path_of(&self, session_id: &str) -> PathBuf {
        let name = safe_name(session_id, "~session-");
        self.folder.join(format!("{name}.jsonl"))
    }

    /// Works on the file of a session.
    fn work<T: Send + 'static>(
        &self,
        session: &Session,
        work: impl FnOnce(&Path) -> Result<T> + Send + 'static,
    ) -> BoxFuture<'static, Result<T>> {
        let folder = Arc::clone(&self.folder);
        Box::pin(exclusively(self.path_of(session.id()), move |path| {
            check_place(path, &folder)?;
            work(path)
        }))
    }
}

/// A link can lead to another file of the folder, and nowhere else.
fn check_place(path: &Path, folder: &Path) -> Result<()> {
    let is_link = match path.symlink_metadata() {
        Ok(file) => file.is_symlink(),
        Err(error) if error.kind() == IoKind::NotFound => false,
        Err(error) => return Err(failed("read the history", path, error)),
    };
    let is_inside = |path: PathBuf| path.starts_with(folder);
    if !is_link || path.canonicalize().is_ok_and(is_inside) {
        return Ok(());
    }
    let text = format!(
        "Session history path escaped storage directory: '{}'",
        path.display()
    );
    Err(Error::new(ErrorKind::Storage, text))
}

impl HistoryStore for FileHistory {
    fn id(&self) -> &str {
        &self.id
    }

    fn load<'a>(&'a self, session: &'a Session) -> BoxFuture<'a, Result<Vec<Message>>> {
        let skip_excluded = self.skip_excluded;
        self.work(session, move |path| {
            let mut messages = lines::read(path)?;
            messages.retain(|message| !(skip_excluded && is_excluded(message)));
            Ok(messages)
        })
    }

    fn save<'a>(
        &'a self,
        session: &'a Session,
        messages: &'a [Message],
    ) -> BoxFuture<'a, Result<()>> {
        if messages.is_empty() {
            return Box::pin(std::future::ready(Ok(())));
        }
        let messages = messages.to_vec();
        self.work(session, move |path| lines::append(path, &messages))
    }
}
