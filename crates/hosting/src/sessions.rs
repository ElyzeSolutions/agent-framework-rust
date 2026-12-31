//! Sessions in memory, with a limit.

use std::sync::Arc;

use agent_framework_agent::{SessionKey, SessionStore};
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{BoxFuture, Session};
use serde::Deserialize as _;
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
#[derive(Debug)]
pub struct RecentSessions {
    rows: Shelf<SessionKey, Row>,
    bytes: usize,
}

/// The JSON of a session. One that is too large is not kept, only the mark.
#[derive(Debug, Clone)]
enum Row {
    Kept(Arc<Value>),
    TooLarge,
}

impl RecentSessions {
    /// An empty store with these limits.
    #[must_use]
    pub fn new(limits: ShelfLimits) -> Self {
        Self {
            rows: Shelf::new(limits).shared_by(owner_of),
            bytes: 32 * 1024 * 1024,
        }
    }

    /// The most bytes of the JSON of one session. Without this setting: 32 MiB. Pictures and files in the messages count too.
    #[must_use]
    pub fn session_bytes(mut self, most: usize) -> Self {
        self.bytes = most;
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
            Some(Row::Kept(json)) => Ok(Some(Session::deserialize(&*json)?)),
            Some(Row::TooLarge) => {
                let text = "The session is larger than the store of the sessions allows.";
                Err(Error::new(ErrorKind::Storage, text).with_source(HostError::too_long()))
            }
        }
    }

    fn write(&self, key: &SessionKey, session: &Session) -> Result<()> {
        let mut size = Size(0);
        serde_json::to_writer(&mut size, session)?;
        let row = if size.0 > self.bytes {
            tracing::warn!(
                bytes = size.0,
                "a session is too large and takes no new run"
            );
            Row::TooLarge
        } else {
            Row::Kept(Arc::new(serde_json::to_value(session)?))
        };
        self.rows.put(key.clone(), row);
        Ok(())
    }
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
    /// Keeps 1000 sessions of at most 32 MiB, without a limit of time.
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
