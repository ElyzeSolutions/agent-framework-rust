//! Notes in files.

use std::fmt;
use std::fs;
use std::io::{self, ErrorKind as Io, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, Result};
use sha2::{Digest, Sha256};

use super::{JournalNote, JournalStore, SavedNote, TurnKey};

/// Files that are not finished, and folders on their way out.
const WORK: &str = "work";
/// A note can go away between two looks at its folder. Then the reader looks again.
const LOOKS: u32 = 20;

/// Notes in a folder of a local disk. Many programs on one machine can use the same folder. A network drive is not safe: many of them
/// do not have the operations that make a write one step.
///
/// Each turn has a folder, and each write makes a new file with a higher number. A hard link makes the file, so two workers cannot
/// write the same number, and nobody reads half a file. Names of files are hashes.
#[derive(Clone)]
pub struct FileJournal(Arc<PathBuf>);

impl FileJournal {
    /// Uses this folder, and makes it when it is not there. Only the user of the program can read what it makes.
    ///
    /// # Errors
    /// The folder cannot be made.
    pub fn new(folder: impl Into<PathBuf>) -> Result<Self> {
        let folder = folder.into();
        make_folder(&folder.join(WORK)).map_err(|error| failed("made", &error))?;
        Ok(Self(Arc::new(folder)))
    }

    fn session(&self, session: &str) -> PathBuf {
        self.0.join(hash(session))
    }

    fn turn(&self, key: &TurnKey) -> PathBuf {
        self.session(&key.session).join(hash(&key.turn))
    }

    /// Makes the first note of a turn. `None`: there is one.
    fn first(&self, turn: &Path, note: &JournalNote) -> io::Result<Option<u64>> {
        // A later note of a turn that was removed must not look like a note of this one, so numbers start at the time.
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let nanos = now.unwrap_or_default().as_nanos();
        let number = u64::try_from(nanos).unwrap_or(u64::MAX / 2);
        let work = self.work();
        make_folder(&work)?;
        write_file(&work.join(name(number)), note)?;
        // The folder comes with the note in it. This fails when the turn has a folder with a note.
        let mut moved = fs::rename(&work, turn);
        if moved
            .as_ref()
            .is_err_and(|error| error.kind() == Io::NotFound)
        {
            if let Some(session) = turn.parent() {
                make_folder(session)?;
            }
            moved = fs::rename(&work, turn);
        }
        if moved.is_ok() {
            return Ok(Some(number));
        }
        fs::remove_dir_all(&work)?;
        if turn.is_dir() {
            return Ok(None);
        }
        moved.map(|()| None)
    }

    /// Makes the note after `old`. `None`: somebody was faster, or the note is gone.
    fn next(&self, turn: &Path, old: u64, note: &JournalNote) -> io::Result<Option<u64>> {
        let number = old.saturating_add(1);
        if newest(turn)?.is_none_or(|newest| newest != old) {
            return Ok(None);
        }
        let work = self.work();
        write_file(&work, note)?;
        let linked = fs::hard_link(&work, turn.join(name(number)));
        fs::remove_file(&work)?;
        match linked {
            Ok(()) => {}
            Err(error) if matches!(error.kind(), Io::AlreadyExists | Io::NotFound) => {
                return Ok(None);
            }
            Err(error) => return Err(error),
        }
        // Somebody could have removed the turn and started it again before the link. Then the new one has a higher number.
        if newest(turn)? != Some(number) {
            return Ok(None);
        }
        gone(fs::remove_file(turn.join(name(old))))?;
        Ok(Some(number))
    }

    fn work(&self) -> PathBuf {
        let name = uuid::Uuid::new_v4().simple().to_string();
        self.0.join(WORK).join(name)
    }

    /// Takes the folder away in one step, and then removes its files.
    fn remove_folder(&self, folder: &Path) -> io::Result<()> {
        let work = self.work();
        match fs::rename(folder, &work) {
            Ok(()) => gone(fs::remove_dir_all(&work)),
            Err(error) => gone(Err(error)),
        }
    }

    fn purge_all(&self, now: SystemTime) -> io::Result<()> {
        for session in folders(&self.0)? {
            if session.ends_with(WORK) {
                continue;
            }
            for turn in folders(&session)? {
                let Some(number) = newest(&turn)? else {
                    continue;
                };
                let expires = match fs::read_to_string(turn.join(name(number))) {
                    Ok(text) => split(&text).map(|(expires, _)| expires),
                    Err(error) => {
                        gone(Err(error))?;
                        continue;
                    }
                };
                if expires.is_none_or(|expires| expires <= now) {
                    self.remove_folder(&turn)?;
                }
            }
            // It fails when a turn is in it, and that is right.
            let _is_empty = fs::remove_dir(&session);
        }
        Ok(())
    }

    /// Disks are slow, so the work is not done on a thread of the runtime.
    fn run<'a, T: Send + 'static>(
        &self,
        action: &'static str,
        work: impl FnOnce(&Self) -> io::Result<T> + Send + 'static,
    ) -> BoxFuture<'a, Result<T>> {
        let own = self.clone();
        Box::pin(async move {
            let done = tokio::task::spawn_blocking(move || work(&own)).await;
            let done = done.unwrap_or_else(|_| Err(io::Error::other("the work stopped")));
            done.map_err(|error| failed(action, &error))
        })
    }
}

impl JournalStore for FileJournal {
    fn read<'a>(&'a self, key: &'a TurnKey) -> BoxFuture<'a, Result<Option<SavedNote>>> {
        let turn = self.turn(key);
        self.run("read", move |_| {
            for _ in 0..LOOKS {
                let Some(number) = newest(&turn)? else {
                    return Ok(None);
                };
                let text = match fs::read_to_string(turn.join(name(number))) {
                    Ok(text) => text,
                    Err(error) => {
                        gone(Err(error))?;
                        continue;
                    }
                };
                let text = split(&text).map_or("", |(_, text)| text).to_owned();
                return Ok(Some(SavedNote {
                    text,
                    revision: number.to_string(),
                }));
            }
            Err(io::Error::other("the note changes all the time"))
        })
    }

    fn write<'a>(
        &'a self,
        key: &'a TurnKey,
        expected: Option<&'a str>,
        note: JournalNote,
    ) -> BoxFuture<'a, Result<Option<String>>> {
        let turn = self.turn(key);
        let expected = expected.map(str::parse);
        self.run("written", move |own| {
            let number = match expected {
                None => own.first(&turn, &note)?,
                Some(Ok(old)) => own.next(&turn, old, &note)?,
                Some(Err(_)) => None,
            };
            Ok(number.map(|number| number.to_string()))
        })
    }

    fn remove<'a>(&'a self, key: &'a TurnKey) -> BoxFuture<'a, Result<()>> {
        let turn = self.turn(key);
        self.run("removed", move |own| own.remove_folder(&turn))
    }

    fn remove_session<'a>(&'a self, session: &'a str) -> BoxFuture<'a, Result<()>> {
        let session = self.session(session);
        self.run("removed", move |own| own.remove_folder(&session))
    }

    fn purge(&self, now: SystemTime) -> BoxFuture<'_, Result<()>> {
        self.run("removed", move |own| own.purge_all(now))
    }
}

impl fmt::Debug for FileJournal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("FileJournal").field(&self.0).finish()
    }
}

/// The path of the disk stays out of the text: it can have the name of a person.
fn failed(action: &str, error: &io::Error) -> Error {
    Error::new(
        ErrorKind::Storage,
        format!(
            "The notes about a turn cannot be {action}: {}.",
            error.kind()
        ),
    )
}

/// What is not there any more needs no removal.
fn gone(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(error) if error.kind() == Io::NotFound => Ok(()),
        result => result,
    }
}

fn hash(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    let mut name = String::with_capacity(64);
    for byte in digest {
        for half in [byte >> 4, byte & 15] {
            name.extend(char::from_digit(half.into(), 16));
        }
    }
    name
}

fn name(number: u64) -> String {
    format!("{number:020}")
}

/// The highest number in the folder. No folder: no number.
fn newest(turn: &Path) -> io::Result<Option<u64>> {
    let files = match fs::read_dir(turn) {
        Ok(files) => files,
        Err(error) if error.kind() == Io::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut newest = None;
    for file in files {
        let number = file?
            .file_name()
            .to_str()
            .and_then(|name| name.parse().ok());
        newest = newest.max(number);
    }
    Ok(newest)
}

fn folders(folder: &Path) -> io::Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) => return gone(Err(error)).map(|()| Vec::new()),
    };
    entries.map(|entry| Ok(entry?.path())).collect()
}

/// The first line has the end of the time of the note, in seconds since 1970.
fn write_file(path: &Path, note: &JournalNote) -> io::Result<()> {
    let expires = note.expires.duration_since(UNIX_EPOCH).unwrap_or_default();
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    writeln!(file, "{}", expires.as_secs())?;
    file.write_all(note.text.as_bytes())?;
    // A tool starts after this, so the note must survive a loss of power.
    file.sync_all()
}

fn split(text: &str) -> Option<(SystemTime, &str)> {
    let (expires, text) = text.split_once('\n')?;
    let expires = expires.parse().ok()?;
    let expires = UNIX_EPOCH.checked_add(Duration::from_secs(expires))?;
    Some((expires, text))
}

fn make_folder(path: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(path)
}
