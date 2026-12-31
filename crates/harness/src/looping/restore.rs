//! Takes a session back to what it was before the loop.

use std::collections::BTreeSet;

use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{Session, keys};
use serde_json::Value;

/// These stay as they are now. The first one says which results the model did not get: an old one would give results a second time or
/// lose some. The second one has messages that a person wrote during the loop. The third one has what a person allowed: a right that
/// the person took back must not return, and one that came with the input of the loop must not go away.
const LIVE: [&str; 3] = [keys::SETTLEMENT, keys::LATE_MESSAGES, keys::APPROVALS];

/// A session as it was.
pub(super) struct Snapshot {
    session: Session,
    service_id: Option<Value>,
    state: JsonMap,
    /// Keys of the conditions and of the approvals that stay too.
    live: BTreeSet<String>,
}

impl Snapshot {
    pub(super) fn of(session: &Session, live: BTreeSet<String>) -> Result<Self> {
        Ok(Self {
            live,
            session: session.clone(),
            service_id: session.service_id(),
            state: session.state()?,
        })
    }

    fn is_live(&self, key: &str) -> bool {
        LIVE.contains(&key) || self.live.contains(key)
    }

    /// Takes the session back. It can be done several times.
    pub(super) fn restore(&self) -> Result<()> {
        // A run that works would lose its state, and would then write a part of it again.
        let lease = self.session.begin_run()?;
        let session = lease.session();
        for key in session.state()?.keys() {
            if !self.state.contains_key(key) && !self.is_live(key) {
                session.remove(key);
            }
        }
        for (key, value) in &self.state {
            if !self.is_live(key) {
                session.set(key, value.clone());
            }
        }
        session.set_service_id(self.service_id.clone());
        Ok(())
    }
}
