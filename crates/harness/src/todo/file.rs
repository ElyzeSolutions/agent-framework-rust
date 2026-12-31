//! The list in a file.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use agent_framework_agent::files::{MoveFile, SystemMove, replace_file, safe_name};
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{BoxFuture, Session};
use serde_json::{Value, json};

use super::{TodoList, TodoStore};
use crate::state::type_name;
use crate::work::{Locks, blocking};

/// The start of the name of a folder for an id that cannot be a name itself.
const PREFIX: &str = "~todo-";

/// Work on one file goes one after the other. The right belongs to the work, so it also holds when somebody drops the future.
static LOCKS: Locks<PathBuf> = Locks::new();

/// Keeps each list in one JSON file: `<base>/<session>/todos.<provider>.json`.
///
/// With [`with_owner`](Self::with_owner) the folder of the session is in a folder of its owner. The names are the ones of the Python
/// version. A reader never sees half a file.
///
/// Only people that you trust may write into the folder.
#[derive(Clone)]
pub struct TodoFileStore {
    base: Arc<Path>,
    owner: Option<Owner>,
    file_name: Arc<str>,
    mover: Arc<dyn MoveFile>,
}

/// Where the folder of an owner is.
#[derive(Debug, Clone)]
struct Owner {
    state_key: Arc<str>,
    prefix: Arc<str>,
    kind: Arc<str>,
}

impl fmt::Debug for TodoFileStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TodoFileStore")
            .field("base", &self.base)
            .field("owner", &self.owner)
            .field("file_name", &self.file_name)
            .finish_non_exhaustive()
    }
}

impl TodoFileStore {
    /// Uses a folder. The first save makes it.
    pub fn new(base: impl Into<PathBuf>) -> Self {
        Self {
            base: base.into().into(),
            owner: None,
            file_name: "todos.json".into(),
            mover: Arc::new(SystemMove),
        }
    }

    /// Keeps the sessions of each owner apart: `<base>/<prefix><owner>/<kind>/<session>`.
    ///
    /// The id of the owner is the value of `state_key` in the state of the session. Without this value, loading and saving is an
    /// error.
    #[must_use]
    pub fn with_owner(mut self, state_key: &str, prefix: &str, kind: &str) -> Self {
        self.owner = Some(Owner {
            state_key: state_key.into(),
            prefix: prefix.into(),
            kind: kind.into(),
        });
        self
    }

    /// Sets the name of the files, for example `tasks.json`. The id of the provider goes before the ending.
    #[must_use]
    pub fn with_file_name(mut self, name: impl Into<Arc<str>>) -> Self {
        self.file_name = name.into();
        self
    }

    /// Sets how a complete file gets to its place.
    #[must_use]
    pub fn with_mover(mut self, mover: impl MoveFile + 'static) -> Self {
        self.mover = Arc::new(mover);
        self
    }

    /// The file of a session.
    ///
    /// # Errors
    ///
    /// The session has no owner, or its id or a setting would lead to another folder.
    pub fn path_of(&self, session: &Session, source_id: &str) -> Result<PathBuf> {
        let mut path = PathBuf::new();
        if let Some(owner) = &self.owner {
            let id = safe_name(&owner_of(session, &owner.state_key)?, PREFIX);
            path.push(format!("{}{id}", owner.prefix));
            path.push(&*owner.kind);
        }
        let id = session.id();
        if id.contains(['/', '\\']) {
            let text = format!("TodoFileStore session_id must not contain path separators: '{id}'");
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        path.push(safe_name(id, PREFIX));
        let source = safe_name(source_id, PREFIX);
        let (stem, ending) = match self.file_name.rsplit_once('.') {
            Some((stem, ending)) if !stem.is_empty() => (stem, ending),
            _ => (&*self.file_name, "json"),
        };
        path.push(format!("{stem}.{source}.{ending}"));
        let is_inside = |part| matches!(part, Component::Normal(_));
        if !path.components().all(is_inside) {
            return Err(escaped(id));
        }
        Ok(self.base.join(path))
    }

    async fn work<T: Send + 'static>(
        &self,
        session: &Session,
        source_id: &str,
        work: impl FnOnce(&Path) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let path = self.path_of(session, source_id)?;
        let base = Arc::clone(&self.base);
        let id = session.id().to_owned();
        let held = LOCKS.hold(path.clone()).await;
        blocking(move || {
            let _held = held;
            if !is_inside(&base, &path).map_err(|error| failed("find", &path, error))? {
                return Err(escaped(&id));
            }
            work(&path)
        })
        .await?
    }
}

fn owner_of(session: &Session, key: &str) -> Result<String> {
    let owner = session.get::<Value>(key)?;
    match owner {
        None | Some(Value::Null) => {
            let text = format!(
                "TodoFileStore requires session.state['{key}'] to be set for file-backed storage."
            );
            Err(Error::new(ErrorKind::InvalidValue, text))
        }
        Some(Value::String(id)) => Ok(id),
        Some(Value::Number(id)) => Ok(id.to_string()),
        Some(other) => {
            let got = type_name(&other);
            let text = format!("session.state['{key}'] must be a text or a number; got {got}.");
            Err(Error::new(ErrorKind::InvalidType, text))
        }
    }
}

fn escaped(session_id: &str) -> Error {
    let text = format!("Todo file path escaped base directory for session_id '{session_id}'.");
    Error::new(ErrorKind::InvalidValue, text)
}

/// True when no link leads out of the base folder. The part of the path that does not exist yet cannot have a link.
fn is_inside(base: &Path, path: &Path) -> io::Result<bool> {
    if !base.exists() {
        return Ok(true);
    }
    let there = |path: &&Path| path.symlink_metadata().is_ok();
    let Some(deepest) = path.ancestors().find(there) else {
        return Ok(true);
    };
    Ok(deepest.canonicalize()?.starts_with(base.canonicalize()?))
}

fn failed(what: &str, path: &Path, error: io::Error) -> Error {
    let text = format!("Cannot {what} '{}': {error}", path.display());
    Error::new(ErrorKind::Storage, text).with_source(error)
}

fn read(path: &Path) -> Result<TodoList> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(TodoList::default()),
        Err(error) => return Err(failed("read", path, error)),
    };
    let place = format!("Todo file '{}'", path.display());
    let damaged = |problem: &str| Error::new(ErrorKind::Storage, format!("{place} {problem}"));
    let saved: Value = serde_json::from_str(&text)
        .map_err(|error| damaged("is not valid JSON.").with_source(error))?;
    let saved: &JsonMap = saved
        .as_object()
        .ok_or_else(|| damaged("must contain a JSON object."))?;
    let items_in = format!("todo file '{}'", path.display());
    TodoList::from_json(saved, &place, &items_in)
}

fn write(path: &Path, list: &TodoList, mover: &dyn MoveFile) -> Result<()> {
    let (items, next_id) = list.to_json()?;
    let text = format!("{}\n", json!({"items": items, "next_id": next_id}));
    let folder = path.parent().map_or(Ok(()), fs::create_dir_all);
    let written = folder.and_then(|()| replace_file(path, text.as_bytes(), mover));
    written.map_err(|error| failed("save", path, error))
}

impl TodoStore for TodoFileStore {
    fn load<'a>(
        &'a self,
        session: &'a Session,
        source_id: &'a str,
    ) -> BoxFuture<'a, Result<TodoList>> {
        Box::pin(self.work(session, source_id, read))
    }

    fn save<'a>(
        &'a self,
        session: &'a Session,
        source_id: &'a str,
        list: TodoList,
    ) -> BoxFuture<'a, Result<()>> {
        let mover = Arc::clone(&self.mover);
        Box::pin(self.work(session, source_id, move |path| {
            write(path, &list, mover.as_ref())
        }))
    }
}
