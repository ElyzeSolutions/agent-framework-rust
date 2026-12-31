//! The responses that run now, and the newest ones that ended.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use agent_framework_core::StopToken;
use agent_framework_hosting::{Journal, JournalReader};

/// The most bytes that a response keeps for a reader who comes again.
const MOST_BYTES: usize = 4 * 1024 * 1024;
/// The most responses that stay after their end.
const MOST_ENDED: usize = 20;

/// All responses that somebody can stop or read again.
#[derive(Debug, Default)]
pub struct Active(Arc<Mutex<Rows>>);

#[derive(Debug, Default)]
struct Rows {
    all: HashMap<String, Row>,
    ended: VecDeque<String>,
}

#[derive(Debug, Clone)]
struct Row {
    stop: StopToken,
    journal: Journal<Arc<str>>,
}

/// What a request to stop a response did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Cancelled {
    /// The run stops.
    Stopped,
    /// It had ended before.
    Ended,
    /// Nobody knows this response.
    Unknown,
}

impl Cancelled {
    /// The word for the answer.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Stopped => "cancelled",
            Self::Ended => "already_completed",
            Self::Unknown => "not_found",
        }
    }
}

/// The events of a response from a place on.
pub type Replay = JournalReader<Arc<str>>;

/// The place of a run. When the run ends in any way, it ends the journal.
#[derive(Debug)]
#[must_use = "the journal of the run ends when this value is dropped"]
pub(super) struct ActivePlace {
    rows: Arc<Mutex<Rows>>,
    id: String,
    journal: Journal<Arc<str>>,
}

fn lock(rows: &Mutex<Rows>) -> MutexGuard<'_, Rows> {
    rows.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Active {
    pub(super) fn begin(&self, id: &str, stop: StopToken) -> ActivePlace {
        let journal = Journal::new(MOST_BYTES);
        let row = Row {
            stop,
            journal: journal.clone(),
        };
        lock(&self.0).all.insert(id.to_owned(), row);
        ActivePlace {
            rows: Arc::clone(&self.0),
            id: id.to_owned(),
            journal,
        }
    }

    fn row(&self, id: &str) -> Option<Row> {
        lock(&self.0).all.get(id).cloned()
    }

    /// Stops a run and waits a moment for its end.
    pub async fn cancel(&self, id: &str) -> Cancelled {
        const LONGEST: Duration = Duration::from_secs(1);
        let Some(row) = self.row(id) else {
            return Cancelled::Unknown;
        };
        if row.journal.has_ended() {
            return Cancelled::Ended;
        }
        row.stop.stop("the user stopped it");
        let mut reader = row.journal.read(u64::MAX);
        // After its end the journal gives nothing more, also to a reader that is far ahead.
        let _ = tokio::time::timeout(LONGEST, reader.next()).await;
        Cancelled::Stopped
    }

    /// Reads a response again. The event with this number and all before it are left out.
    #[must_use]
    pub fn read(&self, id: &str, after: u64) -> Option<Replay> {
        // The first event has the number 1 and the first place, which is 0.
        self.row(id).map(|row| row.journal.read(after))
    }

    /// Stops all runs, for the end of the server.
    pub fn stop_all(&self) {
        let rows: Vec<Row> = lock(&self.0).all.values().cloned().collect();
        for row in rows {
            row.stop.stop("the server ends");
        }
    }

    /// The number of runs that did not end.
    #[must_use]
    pub fn running(&self) -> usize {
        let rows = lock(&self.0);
        rows.all
            .values()
            .filter(|row| !row.journal.has_ended())
            .count()
    }
}

impl ActivePlace {
    pub(super) fn write(&self, frame: &str) {
        self.journal.write(Arc::from(frame), frame.len());
    }
}

impl Drop for ActivePlace {
    fn drop(&mut self) {
        self.journal.end();
        let mut rows = lock(&self.rows);
        rows.ended.push_back(self.id.clone());
        while rows.ended.len() > MOST_ENDED {
            if let Some(old) = rows.ended.pop_front() {
                rows.all.remove(&old);
            }
        }
    }
}
