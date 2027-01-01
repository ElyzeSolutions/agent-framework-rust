//! The sessions that took the place of another one.

use std::sync::Arc;

use agent_framework_agent::SessionKey;
use agent_framework_core::Session;

use crate::shelf::owner_of;
use crate::{Shelf, ShelfLimits};

/// So many ids stay in memory. Each one is a short text.
const MOST: usize = 100_000;

/// The ids of these sessions. A store in memory can forget such a session.
pub(crate) struct Restarts(Shelf<SessionKey, Arc<str>>);

impl Restarts {
    pub(crate) fn new() -> Self {
        let limits = ShelfLimits {
            entries: MOST,
            idle: None,
        };
        Self(Shelf::new(limits).shared_by(owner_of))
    }

    pub(crate) fn add(&self, key: &SessionKey, session: &Session) {
        self.0.put(key.clone(), session.id().into());
    }

    /// The session with the id that it had.
    pub(crate) fn session(&self, key: &SessionKey) -> Option<Session> {
        self.0.get(key).map(|id| Session::with_id(&*id))
    }
}
