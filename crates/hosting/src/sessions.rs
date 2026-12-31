//! Sessions in memory, with a limit.

use std::sync::Arc;

use agent_framework_agent::{SessionKey, SessionStore};
use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, Session};
use serde::Deserialize as _;
use serde_json::Value;

use crate::shelf::owner_of;
use crate::{Shelf, ShelfLimits};

/// Keeps the sessions that were used last in memory. The others are forgotten. A person with many sessions loses the own old ones, and
/// not the ones of others.
///
/// It is good for one process and for tests. A server whose conversations must live longer needs a store outside of the process.
#[derive(Debug)]
pub struct RecentSessions(Shelf<SessionKey, Arc<Value>>);

impl RecentSessions {
    /// An empty store with these limits.
    #[must_use]
    pub fn new(limits: ShelfLimits) -> Self {
        Self(Shelf::new(limits).shared_by(owner_of))
    }

    /// How many sessions are here.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// True when no session is here.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn read(&self, key: &SessionKey) -> Result<Option<Session>> {
        let session = self.0.get(key);
        let session = session.map(|json| Session::deserialize(&*json));
        Ok(session.transpose()?)
    }

    fn write(&self, key: &SessionKey, session: &Session) -> Result<()> {
        let json = Arc::new(serde_json::to_value(session)?);
        self.0.put(key.clone(), json);
        Ok(())
    }
}

impl Default for RecentSessions {
    /// Keeps 1000 sessions without a limit of time.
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
        self.0.remove(key);
        Box::pin(std::future::ready(Ok(())))
    }
}
