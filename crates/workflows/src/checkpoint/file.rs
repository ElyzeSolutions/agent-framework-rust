//! Checkpoints as files, one for each checkpoint.

use std::collections::HashMap;
use std::io::Write as _;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError, Weak};

use agent_framework_core::BoxFuture;
use agent_framework_core::telemetry::log_text;
use agent_framework_core::types::{Error, Result};
use tokio::sync::{Mutex as Turn, OwnedMutexGuard};
use tracing::{debug, warn};

use super::memory::{encode, not_found};
use super::{CheckpointStorage, WorkflowCheckpoint, checkpoint_error};

/// Saves each checkpoint as `<id>.json` in one folder. An id with `/`, for example `batch/one`, makes folders inside of it.
///
/// A reader never sees a half file: a new file gets its name only when it is complete. Two saves with the same id happen in the
/// order of their calls, also from two storages of one process. When a save is done, the checkpoint is on the disk: a power failure
/// does not take it away, and it never leaves an empty or half file under the name of a checkpoint. When the disk refuses the last step,
/// the save fails, and the same checkpoint can be saved again. Some file systems do not have this step for a folder. There, the newest
/// checkpoints can be missing after a power failure.
#[derive(Debug, Clone)]
pub struct FileCheckpointStorage {
    folder: PathBuf,
}

/// One line of waiting saves for each file. A line that nobody uses goes away.
static LINES: LazyLock<Mutex<HashMap<PathBuf, Weak<Turn<()>>>>> = LazyLock::new(Mutex::default);

fn line(path: &Path) -> Arc<Turn<()>> {
    let mut lines = LINES.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(line) = lines.get(path).and_then(Weak::upgrade) {
        return line;
    }
    lines.retain(|_, line| line.strong_count() > 0);
    let line = Arc::new(Turn::new(()));
    lines.insert(path.to_owned(), Arc::downgrade(&line));
    line
}

impl FileCheckpointStorage {
    /// Uses a folder. The folder is made when it does not exist.
    ///
    /// # Errors
    ///
    /// The folder cannot be made.
    pub fn new(folder: impl Into<PathBuf>) -> Result<Self> {
        let folder = folder.into();
        std::fs::create_dir_all(&folder)
            .and_then(|()| folder.canonicalize())
            .map(|folder| Self { folder })
            .map_err(|error| failed("The folder for checkpoints cannot be used", error))
    }

    /// The folder.
    #[must_use]
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// The file of a checkpoint. An id can come from outside, so it must not lead out of the folder.
    fn path(&self, checkpoint_id: &str) -> Result<PathBuf> {
        let refused = || checkpoint_error(format!("Invalid checkpoint ID: {checkpoint_id}"));
        // An absolute path of Windows is refused on each system, because the id can come from another one.
        let absolute = |rest: &str| rest.starts_with(['\\', '/']);
        let windows = checkpoint_id.starts_with('\\')
            || checkpoint_id.get(1..2) == Some(":") && checkpoint_id.get(2..).is_some_and(absolute);
        if checkpoint_id.is_empty() || checkpoint_id.contains('\0') || windows {
            return Err(refused());
        }
        let name = PathBuf::from(format!("{checkpoint_id}.json"));
        let mut path = self.folder.clone();
        for part in name.components() {
            match part {
                Component::Normal(part) => path.push(part),
                Component::CurDir => {}
                Component::ParentDir if path != self.folder => {
                    path.pop();
                }
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    return Err(refused());
                }
            }
        }
        // A link inside of the folder can lead out of it.
        let real = path.canonicalize().or_else(|_| {
            let folder = path.parent().unwrap_or(&self.folder);
            let folder = folder.canonicalize()?;
            Ok::<_, std::io::Error>(folder.join(path.file_name().unwrap_or_default()))
        });
        match real {
            Ok(real) if real.starts_with(&self.folder) && real != self.folder => Ok(real),
            Ok(_) => Err(refused()),
            // The parent folder does not exist, so there is no link in it either.
            Err(_) => Ok(path),
        }
    }
}

fn failed(what: &str, error: std::io::Error) -> Error {
    checkpoint_error(format!("{what}: {error}")).with_source(error)
}

/// What the work gave. A failure that nobody takes goes to the log.
struct Outcome<T> {
    result: Option<Result<T>>,
    log: tracing::Dispatch,
}

impl<T> Drop for Outcome<T> {
    fn drop(&mut self) {
        if let Some(Err(error)) = &self.result {
            tracing::dispatcher::with_default(&self.log, || {
                warn!(
                    "The work with a checkpoint file failed after its caller went away: {}",
                    log_text(error)
                );
            });
        }
    }
}

/// Runs work with files beside the async code. The work goes on when its caller goes away. The next work with the same file gets its
/// turn when this one is done and a failure is in the log.
async fn blocking<T: Send + 'static>(
    turn: Option<OwnedMutexGuard<()>>,
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let log = tracing::dispatcher::get_default(Clone::clone);
    tokio::task::spawn_blocking(move || {
        let result = Some(work());
        // Without a caller the outcome comes back and is dropped here.
        drop(sender.send(Outcome { result, log }));
        drop(turn);
    });
    let stopped = || checkpoint_error("The work with a checkpoint file stopped");
    let mut outcome = receiver
        .await
        .map_err(|error| stopped().with_source(error))?;
    outcome.result.take().unwrap_or_else(|| Err(stopped()))
}

fn write(path: &Path, json: &[u8]) -> std::io::Result<()> {
    let folder = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(folder)?;
    let draft = folder.join(format!(".maf-ckpt-{}.tmp", uuid::Uuid::new_v4().simple()));
    let result = std::fs::File::create_new(&draft)
        .and_then(|mut file| {
            file.write_all(json)?;
            // Before the name: else a power failure can leave the name with an empty file, and the old checkpoint is gone.
            file.sync_all()
        })
        .and_then(|()| replace(&draft, path));
    if result.is_err()
        && let Err(error) = std::fs::remove_file(&draft)
    {
        // Safe in a log: `draft` is a file of the program.
        debug!(
            "Failed to remove checkpoint temp file {}: {}",
            draft.display(),
            log_text(&error)
        );
    }
    result?;
    keep_name(folder)
}

/// Brings the new name to the disk too.
fn keep_name(folder: &Path) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};

    // Windows opens no folder as a file, and it writes the name itself.
    if !cfg!(unix) {
        return Ok(());
    }
    match std::fs::File::open(folder).and_then(|folder| folder.sync_all()) {
        // Some file systems cannot do this for a folder.
        Err(error)
            if matches!(
                error.kind(),
                ErrorKind::InvalidInput | ErrorKind::Unsupported
            ) =>
        {
            debug!(kind = ?error.kind(), "The name of a checkpoint file is perhaps not on the disk yet.");
            Ok(())
        }
        Err(error) => {
            let text = format!("the name of its file is perhaps not on the disk: {error}");
            Err(Error::new(error.kind(), text))
        }
        Ok(()) => Ok(()),
    }
}

/// Gives the draft its name. On Windows a reader can hold the old file for a moment.
fn replace(draft: &Path, path: &Path) -> std::io::Result<()> {
    let mut pause = std::time::Duration::from_millis(1);
    for _ in 0..4 {
        match std::fs::rename(draft, path) {
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                std::thread::sleep(pause);
                pause *= 2;
            }
            result => return result,
        }
    }
    std::fs::rename(draft, path)
}

fn read(path: &Path, checkpoint_id: &str) -> Result<WorkflowCheckpoint> {
    let bytes = std::fs::read(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            not_found(checkpoint_id)
        } else {
            failed("A checkpoint cannot be read", error)
        }
    })?;
    let unusable = |what: &str| {
        let text = format!(
            "Checkpoint file for {checkpoint_id} is not valid {what} and cannot be loaded."
        );
        checkpoint_error(text)
    };
    let text = String::from_utf8(bytes).map_err(|error| unusable("UTF-8").with_source(error))?;
    let json: serde_json::Value =
        serde_json::from_str(&text).map_err(|error| unusable("JSON").with_source(error))?;
    serde_json::from_value(json).map_err(|error| {
        let text = format!("Failed to create WorkflowCheckpoint from {checkpoint_id}: {error}");
        checkpoint_error(text).with_source(error)
    })
}

/// The files with checkpoints in a folder and in the folders inside of it. It follows no link to a folder, so it stays inside and comes
/// to an end.
fn files(folder: &Path) -> Result<Vec<PathBuf>> {
    let entries = std::fs::read_dir(folder)
        .map_err(|error| failed("The folder of the checkpoints cannot be read", error))?;
    let mut open = vec![entries];
    let mut found = Vec::new();
    while let Some(entries) = open.pop() {
        for entry in entries.flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                match std::fs::read_dir(&path) {
                    Ok(entries) => open.push(entries),
                    // It can be a folder of the system, and the other checkpoints still count.
                    Err(error) => {
                        warn!(kind = ?error.kind(), "A folder inside of the one with the checkpoints cannot be read.");
                    }
                }
            } else if path
                .extension()
                .is_some_and(|extension| extension == "json")
            {
                found.push(path);
            }
        }
    }
    Ok(found)
}

impl CheckpointStorage for FileCheckpointStorage {
    fn save<'a>(&'a self, checkpoint: &'a WorkflowCheckpoint) -> BoxFuture<'a, Result<String>> {
        Box::pin(async move {
            let id = checkpoint.checkpoint_id.clone();
            let path = self.path(&id)?;
            let json = encode(checkpoint)?;
            let turn: OwnedMutexGuard<()> = line(&path).lock_owned().await;
            // The turn goes into the work. So when the caller goes away, the next save still waits until this file is written.
            blocking(Some(turn), move || {
                write(&path, json.as_bytes())
                    .map_err(|error| failed("A checkpoint cannot be saved", error))
            })
            .await?;
            Ok(id)
        })
    }

    fn load<'a>(&'a self, checkpoint_id: &'a str) -> BoxFuture<'a, Result<WorkflowCheckpoint>> {
        Box::pin(async move {
            let path = self.path(checkpoint_id)?;
            let id = checkpoint_id.to_owned();
            blocking(None, move || read(&path, &id)).await
        })
    }

    fn list<'a>(
        &'a self,
        workflow_name: &'a str,
    ) -> BoxFuture<'a, Result<Vec<WorkflowCheckpoint>>> {
        let (storage, name) = (self.clone(), workflow_name.to_owned());
        Box::pin(blocking(None, move || {
            let mut found = Vec::new();
            for path in files(&storage.folder)? {
                let id = path.file_stem().unwrap_or_default().to_string_lossy();
                match read(&path, &id) {
                    Ok(checkpoint) if checkpoint.workflow_name == name => {
                        // A folder inside can be the one of another storage. Its checkpoints have ids that do not lead to this file.
                        let is_own = path.parent() == Some(&storage.folder)
                            || storage.path(&checkpoint.checkpoint_id).ok().as_ref() == Some(&path);
                        found.extend(is_own.then_some(checkpoint));
                    }
                    Ok(_) => {}
                    Err(error) => {
                        // Safe in a log: `path` is a file of the program, and its name is the id of the checkpoint.
                        warn!(
                            "Failed to read checkpoint file {}: {}",
                            path.display(),
                            log_text(&error)
                        );
                    }
                }
            }
            Ok(found)
        }))
    }

    fn delete<'a>(&'a self, checkpoint_id: &'a str) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            let path = self.path(checkpoint_id)?;
            // On macOS two deletes at the same moment can both succeed, so they wait for each other.
            let turn = line(&path).lock_owned().await;
            blocking(Some(turn), move || match std::fs::remove_file(&path) {
                Ok(()) => Ok(true),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
                Err(error) => Err(failed("A checkpoint cannot be deleted", error)),
            })
            .await
        })
    }
}
