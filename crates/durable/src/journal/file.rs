//! Notes in files.

use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::io::{self, ErrorKind as Io, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, Result};

use super::{JournalNote, JournalStore, SavedNote, TurnKey};
use crate::state::text_digest;

/// Files that are not finished, and folders on their way out.
const WORK: &str = "work";
/// Nobody works on one of them for so long. A program that ended in the middle left it.
const LEFT: Duration = Duration::from_hours(24);
/// A note can go away between two looks at its folder. Then the reader looks again.
const LOOKS: u32 = 20;

/// Notes in a folder of a local disk. Many programs on one machine can use the same folder. A network drive is not safe: many of them
/// do not have the operations that make a write one step.
///
/// Each turn has a folder, and in it one folder with a random name. Each write makes a new file there with a higher number. A hard link
/// makes the file, so two workers cannot write the same number, and nobody reads half a file. When a turn is removed and starts again, it
/// gets another random name, so a late worker of the old one finds nothing. The purge writes a file too: one without a text and without
/// a time says that there is no note. The other names are hashes.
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
        self.0.join(text_digest(session))
    }

    fn turn(&self, key: &TurnKey) -> PathBuf {
        self.session(&key.session).join(text_digest(&key.turn))
    }

    /// Makes the first note of a turn. `None`: there is one.
    fn first(&self, turn: &Path, note: &JournalNote) -> io::Result<Option<String>> {
        match look(turn) {
            Ok(None) => self.first_of_all(turn, note),
            // A purge is not at its end, or its program died.
            Ok(Some(found)) if found.text.is_none() => self.next(turn, &found.place, note),
            Ok(Some(_)) => Ok(None),
            Err(error) => gone(Err(error)).map(|()| None),
        }
    }

    fn first_of_all(&self, turn: &Path, note: &JournalNote) -> io::Result<Option<String>> {
        // A purge that died can leave an empty folder.
        for start in folders(turn)? {
            empty(fs::remove_dir(start))?;
        }
        let place = Place {
            start: uuid::Uuid::new_v4().simple().to_string(),
            number: 1,
        };
        let work = self.work();
        let start = place.folder(&work);
        make_folder(&start)?;
        write_file(&place.file(&work), note)?;
        sync_folder(&start)?;
        sync_folder(&work)?;
        // The folder comes with the note in it. This fails when the turn has a folder with a note.
        let mut moved = fs::rename(&work, turn);
        if moved
            .as_ref()
            .is_err_and(|error| error.kind() == Io::NotFound)
        {
            if let Some(session) = turn.parent() {
                make_folder(session)?;
                sync_folder(&self.0)?;
            }
            moved = fs::rename(&work, turn);
        }
        if moved.is_ok() {
            if let Some(session) = turn.parent() {
                sync_folder(session)?;
            }
            return Ok(Some(place.revision()));
        }
        fs::remove_dir_all(&work)?;
        if turn.is_dir() {
            return Ok(None);
        }
        moved.map(|()| None)
    }

    /// Makes the note after `old`. `None`: somebody was faster, or the note is gone.
    fn next(&self, turn: &Path, old: &Place, note: &JournalNote) -> io::Result<Option<String>> {
        let folder = old.folder(turn);
        if newest(&folder)? != Some(old.number) {
            return Ok(None);
        }
        let new = Place {
            start: old.start.clone(),
            number: old.number.saturating_add(1),
        };
        let work = self.work();
        write_file(&work, note)?;
        let linked = fs::hard_link(&work, new.file(turn));
        fs::remove_file(&work)?;
        match linked {
            Ok(()) => {}
            Err(error) if matches!(error.kind(), Io::AlreadyExists | Io::NotFound) => {
                return Ok(None);
            }
            Err(error) => return Err(error),
        }
        sync_folder(&folder)?;
        gone(fs::remove_file(old.file(turn)))?;
        Ok(Some(new.revision()))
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
                remove_left(&session, now)?;
                continue;
            }
            self.purge_session(&session, now)?;
        }
        Ok(())
    }

    /// Removes the notes that expire at `end` or before.
    fn purge_session(&self, session: &Path, end: SystemTime) -> io::Result<()> {
        for turn in folders(session)? {
            match look(&turn) {
                Ok(None) => {
                    for start in folders(&turn)? {
                        empty(fs::remove_dir(start))?;
                    }
                    empty(fs::remove_dir(&turn))?;
                }
                Ok(Some(found)) if found.expires.is_none_or(|expires| expires <= end) => {
                    self.purge_turn(&turn, &found.place)?;
                }
                Ok(Some(_)) => {}
                // Somebody writes the next note.
                Err(error) => gone(Err(error))?,
            }
        }
        empty(fs::remove_dir(session))
    }

    /// Removes the notes of a turn up to `old`. When another worker writes the next one, that one stays.
    fn purge_turn(&self, turn: &Path, old: &Place) -> io::Result<()> {
        let mark = JournalNote {
            text: String::new(),
            expires: UNIX_EPOCH,
        };
        let Some(mark) = self.next(turn, old, &mark)? else {
            return Ok(());
        };
        let Some(mark) = Place::read(&mark) else {
            return Ok(());
        };
        let folder = mark.folder(turn);
        for entry in fs::read_dir(&folder)? {
            let entry = entry?;
            if number_of(&entry.file_name()).is_none_or(|number| number < mark.number) {
                gone(fs::remove_file(entry.path()))?;
            }
        }
        // The mark goes last. Before that, an older note would count again.
        gone(fs::remove_file(mark.file(turn)))?;
        empty(fs::remove_dir(folder))?;
        empty(fs::remove_dir(turn))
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
                let found = match look(&turn) {
                    Ok(found) => found,
                    Err(error) => {
                        gone(Err(error))?;
                        continue;
                    }
                };
                let saved = found.and_then(|found| {
                    Some(SavedNote {
                        text: found.text?,
                        revision: found.place.revision(),
                    })
                });
                return Ok(saved);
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
        let expected = expected.map(Place::read);
        self.run("written", move |own| match expected {
            None => own.first(&turn, &note),
            Some(Some(old)) => own.next(&turn, &old, &note),
            Some(None) => Ok(None),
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

/// A folder with something in it stays.
fn empty(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(error) if error.kind() == Io::DirectoryNotEmpty => Ok(()),
        result => gone(result),
    }
}

/// Where a note is in the folder of its turn.
struct Place {
    /// The random name of this start of the turn. Empty: the first version had the files in the folder of the turn.
    start: String,
    number: u64,
}

impl Place {
    fn read(revision: &str) -> Option<Self> {
        let (start, number) = revision.split_once('-').unwrap_or(("", revision));
        Some(Self {
            start: start.to_owned(),
            number: number.parse().ok()?,
        })
    }

    fn revision(&self) -> String {
        match self.start.as_str() {
            "" => self.number.to_string(),
            start => format!("{start}-{}", self.number),
        }
    }

    fn folder(&self, turn: &Path) -> PathBuf {
        match self.start.as_str() {
            "" => turn.to_owned(),
            start => turn.join(start),
        }
    }

    fn file(&self, turn: &Path) -> PathBuf {
        self.folder(turn).join(format!("{:020}", self.number))
    }
}

/// The newest file of a turn.
struct Found {
    place: Place,
    /// `None`: the file cannot be read as a note.
    expires: Option<SystemTime>,
    /// `None`: a purge says that there is no note.
    text: Option<String>,
}

/// Looks for the newest file. The error `NotFound` says that somebody removed it in this moment.
fn look(turn: &Path) -> io::Result<Option<Found>> {
    let Some(place) = find(turn)? else {
        return Ok(None);
    };
    let text = fs::read_to_string(place.file(turn))?;
    let (expires, text) = match split(&text) {
        Some((expires, "")) if expires == UNIX_EPOCH => (Some(expires), None),
        Some((expires, text)) => (Some(expires), Some(text.to_owned())),
        None => (None, Some(String::new())),
    };
    Ok(Some(Found {
        place,
        expires,
        text,
    }))
}

fn find(turn: &Path) -> io::Result<Option<Place>> {
    for folder in folders(turn)? {
        if let Some(number) = newest(&folder)? {
            let start = folder.file_name().unwrap_or_default();
            let start = start.to_string_lossy().into_owned();
            return Ok(Some(Place { start, number }));
        }
    }
    let number = newest(turn)?;
    Ok(number.map(|number| Place {
        start: String::new(),
        number,
    }))
}

fn number_of(name: &OsStr) -> Option<u64> {
    name.to_str()?.parse().ok()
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
        newest = newest.max(number_of(&file?.file_name()));
    }
    Ok(newest)
}

fn folders(folder: &Path) -> io::Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) => return gone(Err(error)).map(|()| Vec::new()),
    };
    let mut found = Vec::new();
    for entry in entries {
        let entry = entry?;
        // The system can put files of its own beside them.
        if entry.file_type()?.is_dir() {
            found.push(entry.path());
        }
    }
    Ok(found)
}

/// Removes the work that a program did not finish. It has text of conversations.
fn remove_left(work: &Path, now: SystemTime) -> io::Result<()> {
    for entry in fs::read_dir(work)? {
        let entry = entry?;
        let data = match entry.metadata() {
            Ok(data) => data,
            Err(error) => {
                gone(Err(error))?;
                continue;
            }
        };
        let age = now.duration_since(data.modified()?).unwrap_or_default();
        if age < LEFT {
            continue;
        }
        gone(if data.is_dir() {
            fs::remove_dir_all(entry.path())
        } else {
            fs::remove_file(entry.path())
        })?;
    }
    Ok(())
}

/// The name of a new file is in its folder. Without this it can be lost with the power, although the file itself is safe.
fn sync_folder(folder: &Path) -> io::Result<()> {
    #[cfg(unix)]
    fs::File::open(folder)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = folder;
    Ok(())
}

/// The first line has the end of the time of the note, in seconds since 1970.
fn write_file(path: &Path, note: &JournalNote) -> io::Result<()> {
    let expires = note.expires.duration_since(UNIX_EPOCH).unwrap_or_default();
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    writeln!(file, "{}.{:03}", expires.as_secs(), expires.subsec_millis())?;
    file.write_all(note.text.as_bytes())?;
    // A tool starts after this, so the note must survive a loss of power.
    file.sync_all()
}

fn split(text: &str) -> Option<(SystemTime, &str)> {
    let (expires, text) = text.split_once('\n')?;
    // The first version wrote full seconds.
    let (seconds, millis) = expires.split_once('.').unwrap_or((expires, "0"));
    let rest = Duration::from_secs(seconds.parse().ok()?);
    let rest = rest.checked_add(Duration::from_millis(millis.parse().ok()?))?;
    let expires = UNIX_EPOCH.checked_add(rest)?;
    Some((expires, text))
}

fn make_folder(path: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(path)
}
