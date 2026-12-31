//! The state that an inner agent shares with the outer session.

use std::collections::BTreeSet;

use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{Session, keys};
use serde_json::Value;

/// What the framework itself keeps in a session. It belongs to one agent.
const OF_THE_FRAMEWORK: [&str; 7] = [
    keys::APPROVALS,
    keys::SETTLEMENT,
    keys::BUDGET,
    // Python keeps the used size of the results here.
    "_function_result_payload_budget",
    keys::OPEN_BATCH,
    keys::LATE_MESSAGES,
    keys::TAKEN_MESSAGES,
];

/// A session for the inner agent. Its changes go back to the outer session one time, also when somebody drops the call.
pub(super) struct SharedState {
    outer: Session,
    inner: Session,
    start: JsonMap,
    /// The keys that go in no direction.
    private: BTreeSet<String>,
    is_done: bool,
}

impl SharedState {
    /// Copies the state. The inner agent never gets the conversation of the model service.
    pub(super) fn new(outer: &Session, mut private: BTreeSet<String>) -> Result<Self> {
        private.extend(OF_THE_FRAMEWORK.map(str::to_owned));
        let mut start = outer.state()?;
        start.retain(|key, _| !private.contains(key));
        let inner = Session::with_id(outer.id());
        for (key, value) in &start {
            inner.set(key, value.clone());
        }
        Ok(Self {
            outer: outer.clone(),
            inner,
            start,
            private,
            is_done: false,
        })
    }

    pub(super) fn session(&self) -> &Session {
        &self.inner
    }

    /// Takes over what the inner agent changed.
    pub(super) fn give_back(mut self) -> Result<()> {
        self.merge()
    }

    fn merge(&mut self) -> Result<()> {
        if std::mem::replace(&mut self.is_done, true) {
            return Ok(());
        }
        let end = self.inner.state()?;
        for (key, before) in &self.start {
            // Another tool can have changed the value at the same time. Then its value stays.
            if !end.contains_key(key) && self.outer.get::<Value>(key)?.as_ref() == Some(before) {
                self.outer.remove(key);
            }
        }
        for (key, value) in end {
            if !self.private.contains(&key) && self.start.get(&key) != Some(&value) {
                self.outer.set(&key, value);
            }
        }
        Ok(())
    }
}

impl Drop for SharedState {
    fn drop(&mut self) {
        if let Err(error) = self.merge() {
            tracing::warn!(%error, "the changes of an inner agent did not go back to its session");
        }
    }
}
