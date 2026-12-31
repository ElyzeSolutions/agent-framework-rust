//! Where the notes are.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::Result;

/// The address of the notes about one turn. Both parts come from the program and can have each character and each length, so a store
/// must not build a path or a statement from them.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub struct TurnKey {
    /// The session, or the orchestration.
    pub session: String,
    /// The turn in it.
    pub turn: String,
}

impl TurnKey {
    /// An address.
    pub fn new(session: impl Into<String>, turn: impl Into<String>) -> Self {
        Self {
            session: session.into(),
            turn: turn.into(),
        }
    }
}

/// A note to save. The text is private.
#[derive(Clone)]
#[non_exhaustive]
pub struct JournalNote {
    /// JSON.
    pub text: String,
    /// The store can remove the note after this time.
    pub expires: SystemTime,
}

impl JournalNote {
    /// A note that is good until `expires`.
    #[must_use]
    pub fn new(text: impl Into<String>, expires: SystemTime) -> Self {
        Self {
            text: text.into(),
            expires,
        }
    }
}

impl fmt::Debug for JournalNote {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "JournalNote({} bytes)", self.text.len())
    }
}

/// A saved note.
#[derive(Clone)]
#[non_exhaustive]
pub struct SavedNote {
    /// JSON.
    pub text: String,
    /// Another one after each write. Two notes with the same address and the same revision are the same note, also after the
    /// address was empty for a time.
    pub revision: String,
}

impl SavedNote {
    /// A saved note with its version.
    #[must_use]
    pub fn new(text: impl Into<String>, revision: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            revision: revision.into(),
        }
    }
}

impl fmt::Debug for SavedNote {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SavedNote")
            .field("size", &self.text.len())
            .field("revision", &self.revision)
            .finish()
    }
}

/// A place for notes. All workers of an agent use the same one.
///
/// It must survive the end of a worker. A write is done when it returns: a tool starts directly after it.
pub trait JournalStore: Send + Sync {
    /// Reads the note.
    fn read<'a>(&'a self, key: &'a TurnKey) -> BoxFuture<'a, Result<Option<SavedNote>>>;

    /// Saves a note, but only when nobody wrote since: the address has a note with the revision `expected`, or no note when `expected`
    /// is `None`. The check and the write are one step. Gives the new revision, or `None` when somebody was faster.
    ///
    /// An error of the kind [`InvalidValue`](agent_framework_core::types::ErrorKind::InvalidValue) says that this note can never be
    /// saved, for example because it is too large. Then the turn ends with this error. After each other error a worker tries again.
    fn write<'a>(
        &'a self,
        key: &'a TurnKey,
        expected: Option<&'a str>,
        note: JournalNote,
    ) -> BoxFuture<'a, Result<Option<String>>>;

    /// Removes the note. No note is no error.
    fn remove<'a>(&'a self, key: &'a TurnKey) -> BoxFuture<'a, Result<()>>;

    /// Removes the notes of a session that expire at this time or before. A note with a later end belongs to a new conversation with the
    /// same name, and it stays. The check and the removal of a note are one step. Ends differ by milliseconds.
    fn remove_session<'a>(
        &'a self,
        session: &'a str,
        expires: SystemTime,
    ) -> BoxFuture<'a, Result<()>>;

    /// Removes the notes whose time is over. The check and the removal of a note are one step: a new note in the place of an old one
    /// stays. A store that does it alone does nothing.
    fn purge(&self, now: SystemTime) -> BoxFuture<'_, Result<()>>;
}

/// Notes in the memory of this process, for tests. They do not survive the end of the process. A clone has the same notes.
#[derive(Clone, Default)]
pub struct MemoryJournal(Arc<Mutex<Notes>>);

#[derive(Default)]
struct Notes {
    writes: u64,
    notes: BTreeMap<TurnKey, (u64, JournalNote)>,
}

impl MemoryJournal {
    /// No notes.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, Notes> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl fmt::Debug for MemoryJournal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "MemoryJournal({} notes)", self.lock().notes.len())
    }
}

impl JournalStore for MemoryJournal {
    fn read<'a>(&'a self, key: &'a TurnKey) -> BoxFuture<'a, Result<Option<SavedNote>>> {
        Box::pin(async {
            let all = self.lock();
            let found = all.notes.get(key);
            Ok(found.map(|(revision, note)| SavedNote {
                text: note.text.clone(),
                revision: revision.to_string(),
            }))
        })
    }

    fn write<'a>(
        &'a self,
        key: &'a TurnKey,
        expected: Option<&'a str>,
        note: JournalNote,
    ) -> BoxFuture<'a, Result<Option<String>>> {
        Box::pin(async move {
            let mut all = self.lock();
            let found = all.notes.get(key).map(|(revision, _)| revision.to_string());
            if found.as_deref() != expected {
                return Ok(None);
            }
            all.writes += 1;
            let revision = all.writes;
            all.notes.insert(key.clone(), (revision, note));
            Ok(Some(revision.to_string()))
        })
    }

    fn remove<'a>(&'a self, key: &'a TurnKey) -> BoxFuture<'a, Result<()>> {
        Box::pin(async {
            self.lock().notes.remove(key);
            Ok(())
        })
    }

    fn remove_session<'a>(
        &'a self,
        session: &'a str,
        expires: SystemTime,
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let stays = |key: &TurnKey, note: &JournalNote| {
                key.session != session || note.expires > expires
            };
            let mut all = self.lock();
            all.notes.retain(|key, (_, note)| stays(key, note));
            Ok(())
        })
    }

    fn purge(&self, now: SystemTime) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            self.lock().notes.retain(|_, (_, note)| note.expires > now);
            Ok(())
        })
    }
}
