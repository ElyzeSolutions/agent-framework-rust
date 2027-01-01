//! Sessions in memory, with a limit.

use std::sync::Arc;

use agent_framework_agent::{SessionKey, SessionStore};
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{BoxFuture, Session};
use serde::{Deserialize as _, Serialize};
use serde_json::Value;

use crate::shelf::owner_of;
use crate::{HostError, Shelf, ShelfLimits};

/// Keeps the sessions that were used last in memory. The others are forgotten. A person with many sessions loses the own old ones, and
/// not the ones of others.
///
/// It is good for one process and for tests. A server whose conversations must live longer needs a store outside of the process.
///
/// A session that is too large takes no new run: it cannot be read any more, and the error says so to the caller. The run that made it too
/// large still ends well, so no answer and no result of a tool is lost.
///
/// All sessions together have a limit too. When they are too large, the person with the most bytes loses the session that was not used for
/// the longest time. Its next run starts a new one, as for each forgotten session.
///
/// A session in use is never forgotten to make room, so the store can be above its limits for so long. It is in use while its run is
/// open, or while the program holds a [`Session`] that it loaded or saved here.
#[derive(Debug)]
pub struct RecentSessions {
    rows: Shelf<SessionKey, Row>,
    bytes: usize,
    total: usize,
}

/// The JSON of a session. One that is too large is not kept, only the mark.
#[derive(Debug, Clone)]
enum Row {
    Kept {
        json: Arc<Value>,
        bytes: usize,
        /// The session in use has the other half as a note.
        in_use: Arc<()>,
    },
    TooLarge,
}

impl Row {
    fn bytes(&self) -> usize {
        match self {
            Self::Kept { bytes, .. } => *bytes,
            Self::TooLarge => 0,
        }
    }

    fn is_in_use(&self) -> bool {
        matches!(self, Self::Kept { in_use, .. } if Arc::strong_count(in_use) > 1)
    }
}

/// The place of the note in a session.
const IN_USE: &str = "agent_framework_hosting.recent_sessions";

/// Says that a session is not in use any more, also when somebody still has a clone of it.
pub(crate) fn release(session: &Session) {
    session.set_store_note(IN_USE, ());
}

impl RecentSessions {
    /// An empty store with these limits.
    #[must_use]
    pub fn new(limits: ShelfLimits) -> Self {
        Self {
            rows: Shelf::new(limits)
                .shared_by(owner_of)
                .keeping(Row::is_in_use),
            bytes: 32 * 1024 * 1024,
            total: usize::MAX,
        }
        .total_bytes(1024 * 1024 * 1024)
    }

    /// The most bytes of the JSON of one session. Without this setting: 32 MiB. Pictures and files in the messages count too.
    #[must_use]
    pub fn session_bytes(mut self, most: usize) -> Self {
        self.bytes = most;
        self
    }

    /// The most bytes of the JSON of all sessions together. Without this setting: 1 GiB. One session can never have more than this.
    ///
    /// Call it before the first session. The memory of the process is larger than this number, because a session in memory needs more
    /// room than its JSON.
    #[must_use]
    pub fn total_bytes(mut self, most: usize) -> Self {
        self.total = most;
        self.rows = self.rows.weighing(most, Row::bytes);
        self
    }

    /// How many sessions are here.
    #[must_use]
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// True when no session is here.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    fn read(&self, key: &SessionKey) -> Result<Option<Session>> {
        match self.rows.get(key) {
            None => Ok(None),
            Some(Row::Kept { json, in_use, .. }) => {
                let session = Session::deserialize(&*json)?;
                session.set_store_note(IN_USE, in_use);
                Ok(Some(session))
            }
            Some(Row::TooLarge) => {
                let text = "The session is larger than the store of the sessions allows.";
                Err(Error::new(ErrorKind::Storage, text).with_source(HostError::too_long()))
            }
        }
    }

    fn write(&self, key: &SessionKey, session: &Session) -> Result<()> {
        let bytes = json_bytes(session)?;
        let row = if bytes > self.bytes.min(self.total) {
            tracing::warn!(bytes, "a session is too large and takes no new run");
            Row::TooLarge
        } else {
            let json = Arc::new(serde_json::to_value(session)?);
            // A new one for each row: a session that is saved with two keys keeps only the last row.
            let in_use = Arc::new(());
            session.set_store_note(IN_USE, Arc::clone(&in_use));
            Row::Kept {
                json,
                bytes,
                in_use,
            }
        };
        self.rows.put(key.clone(), row);
        Ok(())
    }
}

/// The size of a value as JSON, without a copy of it. It is the weight of the values that a server keeps in memory.
///
/// # Errors
///
/// The value has no JSON form.
pub fn json_bytes(value: &(impl Serialize + ?Sized)) -> Result<usize> {
    let mut size = Size(0);
    serde_json::to_writer(&mut size, value)?;
    Ok(size.0)
}

/// Counts bytes and keeps none.
struct Size(usize);

impl std::io::Write for Size {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 = self.0.saturating_add(bytes.len());
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Default for RecentSessions {
    /// Keeps 1000 sessions of at most 32 MiB, and 1 GiB for all together, without a limit of time.
    fn default() -> Self {
        Self::new(ShelfLimits {
            idle: None,
            ..ShelfLimits::default()
        })
    }
}

impl SessionStore for RecentSessions {
    fn load<'a>(&'a self, key: &'a SessionKey) -> BoxFuture<'a, Result<Option<Session>>> {
        Box::pin(std::future::ready(self.read(key)))
    }

    fn save<'a>(&'a self, key: &'a SessionKey, session: &'a Session) -> BoxFuture<'a, Result<()>> {
        Box::pin(std::future::ready(self.write(key, session)))
    }

    fn delete<'a>(&'a self, key: &'a SessionKey) -> BoxFuture<'a, Result<()>> {
        self.rows.remove(key);
        Box::pin(std::future::ready(Ok(())))
    }
}
