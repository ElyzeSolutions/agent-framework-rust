//! Sessions in files.

use std::borrow::Cow;
use std::fmt;
use std::fs;
use std::io::{self, ErrorKind as IoKind};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{BoxFuture, Session};

use super::snapshot::{self, Damage};
use super::{SessionKey, SessionStore};
use crate::files::{MoveFile, SystemMove, exclusively, failed, replace_file, safe_name};

/// The longest id of a key, in letters.
const LONGEST_ID: usize = 128;

/// The start of the name of a file with owners.
const OWNED: &str = "~owned-";

/// Keeps each session in one JSON file.
///
/// The files of keys without an owner are the ones of `FileSessionStore` in the Python version, and both versions can use one folder.
/// The text is readable for everybody who can read the folder. A reader never sees half a file. When two processes save one session,
/// the last one wins.
#[derive(Clone)]
pub struct FileSessionStore {
    folder: Arc<Path>,
    mover: Arc<dyn MoveFile>,
}

impl fmt::Debug for FileSessionStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut debug = f.debug_struct("FileSessionStore");
        debug.field("folder", &self.folder).finish_non_exhaustive()
    }
}

impl FileSessionStore {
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
            folder: real.into(),
            mover: Arc::new(SystemMove),
        })
    }

    /// Sets how a complete file gets to its place.
    #[must_use]
    pub fn with_mover(mut self, mover: impl MoveFile + 'static) -> Self {
        self.mover = Arc::new(mover);
        self
    }

    /// The file of a key.
    ///
    /// # Errors
    ///
    /// The id has more than 128 letters.
    pub fn path_of(&self, key: &SessionKey) -> Result<PathBuf> {
        let id = key.session_id();
        if id.chars().nth(LONGEST_ID).is_some() {
            let text = format!("session_id must be at most {LONGEST_ID} characters");
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        let name = if key.owners().is_empty() {
            safe_name(id, "~session-")
        } else {
            // This text is never a safe name, so the prefix keeps it apart from the keys without an owner.
            safe_name(&serde_json::to_string(&(id, key.owners()))?, OWNED)
        };
        Ok(self.folder.join(format!("{name}.json")))
    }

    async fn work<T: Send + 'static>(
        &self,
        key: &SessionKey,
        work: impl FnOnce(&Path) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        exclusively(self.path_of(key)?, move |path| {
            refuse_link(path)?;
            work(path)
        })
        .await
    }
}

/// Another program could lead us out of the folder with a link.
fn refuse_link(path: &Path) -> Result<()> {
    if !path.symlink_metadata().is_ok_and(|file| file.is_symlink()) {
        return Ok(());
    }
    let path = path.display();
    let text = format!("Session path escaped storage directory: '{path}'");
    Err(Error::new(ErrorKind::Storage, text))
}

impl SessionStore for FileSessionStore {
    fn load<'a>(&'a self, key: &'a SessionKey) -> BoxFuture<'a, Result<Option<Session>>> {
        mark_feature_used(features::SESSION_STORE);
        let mover = Arc::clone(&self.mover);
        Box::pin(self.work(key, move |path| read(path, mover.as_ref())))
    }

    fn save<'a>(&'a self, key: &'a SessionKey, session: &'a Session) -> BoxFuture<'a, Result<()>> {
        mark_feature_used(features::SESSION_STORE);
        let mover = Arc::clone(&self.mover);
        let session = session.clone();
        // The JSON is made under the lock. Else a save that waited could put an older state over a newer one.
        Box::pin(self.work(key, move |path| {
            let written = replace_file(path, &snapshot::write(&session)?, mover.as_ref());
            written.map_err(|error| failed("save the session", path, error))
        }))
    }

    fn delete<'a>(&'a self, key: &'a SessionKey) -> BoxFuture<'a, Result<()>> {
        mark_feature_used(features::SESSION_STORE);
        Box::pin(self.work(key, |path| match fs::remove_file(path) {
            Err(error) if error.kind() != IoKind::NotFound => {
                Err(failed("remove the session", path, error))
            }
            _ => Ok(()),
        }))
    }
}

fn read(path: &Path, mover: &dyn MoveFile) -> Result<Option<Session>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == IoKind::NotFound => return Ok(None),
        Err(error) => return Err(failed("read the session", path, error)),
    };
    let name = path.display();
    let error = |text| Error::new(ErrorKind::Storage, text);
    match snapshot::read(&bytes) {
        Ok(session) => Ok(Some(session)),
        Err(Damage::Unknown { text, cause }) => {
            let error = error(format!("{text} in '{name}'."));
            Err(match cause {
                Some(cause) => error.with_source(cause),
                None => error,
            })
        }
        Err(Damage::Corrupt(cause)) => {
            let start = format!("Failed to deserialize session from '{name}'");
            Err(match put_aside(path, &bytes, mover) {
                Ok(Some(new)) => error(format!(
                    "{start}. The corrupt snapshot was quarantined to '{}'; retry to create a new session.",
                    new.display()
                ))
                .with_source(cause),
                Ok(None) => error(format!("{start}. The snapshot changed while being read; retry."))
                    .with_source(cause),
                Err(refused) => error(format!(
                    "{start}, and the corrupt snapshot could not be quarantined."
                ))
                .with_source(refused),
            })
        }
    }
}

/// Moves a corrupt file out of the way, so the next read finds no session. A file that another process replaced stays.
fn put_aside(path: &Path, bytes: &[u8], mover: &dyn MoveFile) -> io::Result<Option<PathBuf>> {
    match fs::read(path) {
        Ok(now) if now == bytes => {}
        Err(error) if error.kind() != IoKind::NotFound => return Err(error),
        _ => return Ok(None),
    }
    // The name does not grow with the id: Windows can refuse long paths.
    let new = path.with_file_name(format!(".{}.corrupt", uuid::Uuid::new_v4().simple()));
    mover.move_file(path, &new)?;
    if fs::read(&new)? != bytes {
        // Another program saved a good session directly before the move.
        put_back(path, &new, mover)?;
        return Ok(None);
    }
    // Safe in a log: `named` leaves out a name with an owner in it, and the name of `new` is random.
    tracing::warn!(
        "Session snapshot {} was corrupt; moved it aside to {} so the session can be created again.",
        named(path).display(),
        new.display()
    );
    Ok(Some(new))
}

/// Gives a session that is not corrupt its place again. A still newer one stays there.
fn put_back(path: &Path, aside: &Path, mover: &dyn MoveFile) -> io::Result<()> {
    match fs::hard_link(aside, path) {
        Err(error) if error.kind() != IoKind::AlreadyExists => {
            // Some file systems have no links.
            if path.try_exists()? {
                fs::remove_file(aside)
            } else {
                mover.move_file(aside, path)
            }
        }
        _ => fs::remove_file(aside),
    }
}

/// The path of a snapshot for a log line. The name of a file with owners is Base32, so everybody could read who they are.
fn named(path: &Path) -> Cow<'_, Path> {
    let name = path.file_name().map(|name| name.to_string_lossy());
    if name.is_some_and(|name| name.starts_with(OWNED)) {
        return path.with_file_name(format!("{OWNED}<hidden>")).into();
    }
    path.into()
}
