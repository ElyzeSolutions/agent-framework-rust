//! Takes a session back to what it was before the loop.

use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{Session, keys};
use serde_json::Value;

/// These stay as they are now. The first one says which results the model did not get: an old one would give results a second time or
/// lose some. The second one has messages that a person wrote during the loop.
const LIVE: [&str; 2] = [keys::SETTLEMENT, keys::LATE_MESSAGES];

/// A session as it was.
pub(super) struct Snapshot {
    session: Session,
    service_id: Option<Value>,
    state: JsonMap,
}

impl Snapshot {
    pub(super) fn of(session: &Session) -> Result<Self> {
        Ok(Self {
            session: session.clone(),
            service_id: session.service_id(),
            state: session.state()?,
        })
    }

    /// Takes the session back. It can be done several times.
    pub(super) fn restore(&self) -> Result<()> {
        // A run that works would lose its state, and would then write a part of it again.
        let lease = self.session.begin_run()?;
        let session = lease.session();
        for key in session.state()?.keys() {
            if !self.state.contains_key(key) && !LIVE.contains(&key.as_str()) {
                session.remove(key);
            }
        }
        for (key, value) in &self.state {
            if !LIVE.contains(&key.as_str()) {
                session.set(key, value.clone());
            }
        }
        session.set_service_id(self.service_id.clone());
        Ok(())
    }
}
