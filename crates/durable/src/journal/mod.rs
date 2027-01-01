//! Notes about a turn that is not finished, outside of the entity.
//!
//! An entity saves its state once, at the end of a turn. A worker that stops in the middle leaves nothing, and the next one would call
//! the model and the tools again. The journal has the notes of the first worker: the results of finished tools, the tools that
//! started, and the finished answer. So a finished step does not run again, and a tool that started gets the result "unknown".
//!
//! A durable agent uses it alone. A step of your own that runs an agent can use it too: ask with [`Journal::claim`], look at
//! [`TurnJournal::left`], give the run a [`JournalObserver`], and save the answer with [`TurnJournal::finish`].
//!
//! [`MemoryJournal`] is for tests and [`FileJournal`] for the workers of one machine. `CosmosJournal` in the crate
//! `agent-framework-rust-cosmos` (feature `journal`) is for workers on more than one machine.
//!
//! The notes have the text of the conversation. They are as private as the conversation.

mod file;
mod observer;
mod record;
mod store;
mod turn;

pub use file::FileJournal;
pub use observer::JournalObserver;
pub use store::{JournalNote, JournalStore, MemoryJournal, SavedNote, TurnKey};
pub use turn::{Left, TurnJournal};

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use agent_framework_core::types::Result;
use agent_framework_core::{Clock, SystemClock};
use serde_json::Value;

use record::Record;

/// How many times two workers can meet at one record before one of them waits.
const MEETINGS: u32 = 5;
/// A program removes old notes this often.
const PURGE: Duration = Duration::from_hours(1);
/// 100 years. A longer time counts as this one, because a clock cannot show each time.
const LONGEST: Duration = Duration::from_hours(100 * 365 * 24);

/// The moment after this time.
fn after(now: SystemTime, time: Duration) -> SystemTime {
    now + time.min(LONGEST)
}

/// The notes about turns, with the rules for them. A clone uses the same store.
#[derive(Clone)]
pub struct Journal {
    store: Arc<dyn JournalStore>,
    clock: Arc<dyn Clock>,
    /// The last time that this program removed old notes.
    purged: Arc<Mutex<Option<SystemTime>>>,
    /// A worker that wrote nothing for this time is dead. Default: 60 seconds.
    pub lease: Duration,
    /// Notes stay for this time after the last write. Default: 24 hours. The note of a turn that runs stays at least as long as the right
    /// of its worker, so a time that is shorter than `lease` counts only after the turn.
    pub keep: Duration,
    /// How many times a turn can start. After that it ends with an error. Default: 10.
    pub attempts: u32,
}

/// What the notes say about a turn.
#[non_exhaustive]
pub enum Claim {
    /// The turn belongs to this worker now.
    Ours(Arc<TurnJournal>),
    /// Another worker does it, and said so not long ago. Its right ends at this time.
    Busy(SystemTime),
    /// It is finished with this answer. Only the commit is missing.
    Finished(Value),
    /// A worker started it, and this program cannot say how far it came. It must not start again.
    Lost(Lost),
}

/// The answer is private.
impl fmt::Debug for Claim {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ours(turn) => f.debug_tuple("Ours").field(turn).finish(),
            Self::Busy(until) => f.debug_tuple("Busy").field(until).finish(),
            Self::Finished(_) => f.debug_tuple("Finished").finish_non_exhaustive(),
            Self::Lost(reason) => f.debug_tuple("Lost").field(reason).finish(),
        }
    }
}

/// Why nobody knows how far a turn is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Lost {
    /// Another version of the program wrote the notes.
    Version,
    /// The turn started too often.
    Attempts,
}

impl Journal {
    /// The same store and the same rules.
    pub(crate) fn is_like(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.store, &other.store)
            && (self.lease, self.keep, self.attempts) == (other.lease, other.keep, other.attempts)
    }

    /// Notes in this store.
    pub fn new(store: Arc<dyn JournalStore>) -> Self {
        Self {
            store,
            clock: Arc::new(SystemClock),
            purged: Arc::default(),
            lease: Duration::from_mins(1),
            keep: Duration::from_hours(24),
            attempts: 10,
        }
    }

    /// Uses this clock.
    #[must_use]
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    /// Asks for the right to do a turn.
    ///
    /// # Errors
    /// The store does not answer.
    pub async fn claim(&self, key: &TurnKey) -> Result<Claim> {
        for _ in 0..MEETINGS {
            let now = self.clock.wall();
            let found = self.store.read(key).await?;
            let (old, revision) = match found {
                None => (Record::default(), None),
                Some(note) => match Record::read(&note.text) {
                    Some(record) => (record, Some(note.revision)),
                    None => return Ok(Claim::Lost(Lost::Version)),
                },
            };
            if let Some(answer) = old.answer {
                return Ok(Claim::Finished(answer));
            }
            if let Some(end) = old.right_ends().filter(|end| *end > now) {
                return Ok(Claim::Busy(end));
            }
            if old.attempt >= self.attempts {
                return Ok(Claim::Lost(Lost::Attempts));
            }
            let record = old.next_attempt();
            let turn = TurnJournal::new(self.clone(), key.clone(), record, revision);
            if turn.renew().await? {
                return Ok(Claim::Ours(Arc::new(turn)));
            }
        }
        // The others were faster each time, so one of them works on it.
        Ok(Claim::Busy(after(self.clock.wall(), self.lease)))
    }

    /// Removes the notes of a turn that is saved elsewhere, for example in its entity.
    ///
    /// # Errors
    /// The store does not answer.
    pub async fn forget(&self, key: &TurnKey) -> Result<()> {
        self.store.remove(key).await
    }

    /// Removes all notes of a session. A later session with the same name needs a name of its own here, because a removal can come
    /// late. A durable agent puts the number of the conversation into the name.
    ///
    /// # Errors
    /// The store does not answer.
    pub async fn forget_session(&self, session: &str) -> Result<()> {
        self.store.remove_session(session).await
    }

    /// True once in an hour, for all clones together, and the first time.
    pub(crate) fn is_purge_due(&self) -> bool {
        let now = self.clock.wall();
        let mut last = self.purged.lock().unwrap_or_else(PoisonError::into_inner);
        let is_due = last.is_none_or(|last| {
            // A clock that went back must not stop this.
            now.duration_since(last).map_or(true, |time| time >= PURGE)
        });
        if is_due {
            *last = Some(now);
        }
        is_due
    }

    /// Removes the notes that are older than [`Journal::keep`]. A store that forgets alone does nothing here.
    ///
    /// A durable agent does this once in an hour.
    ///
    /// # Errors
    /// The store does not answer.
    pub async fn purge(&self) -> Result<()> {
        self.store.purge(self.clock.wall()).await
    }
}

impl fmt::Debug for Journal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Journal")
            .field("lease", &self.lease)
            .field("keep", &self.keep)
            .field("attempts", &self.attempts)
            .finish_non_exhaustive()
    }
}
