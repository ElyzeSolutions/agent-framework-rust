//! The state that an inner agent shares with the outer session.

use std::collections::BTreeSet;

use agent_framework_core::telemetry::log_text;
use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{Session, keys};
use serde_json::Value;

/// A session for the inner agent. Its changes go back to the outer session one time, also when somebody drops the call.
pub(super) struct SharedState {
    outer: Session,
    inner: Session,
    start: JsonMap,
    /// Keys that one of the two agents named: handles of a service, approvals, and the histories of the outer agent.
    private: BTreeSet<String>,
    is_done: bool,
}

impl SharedState {
    /// Copies the values of the program.
    pub(super) fn new(outer: &Session, private: BTreeSet<String>) -> Result<Self> {
        let mut start = outer.state()?;
        start.retain(|key, _| is_shared(key, &private));
        let inner = Session::with_id(outer.id());
        for (key, value) in &start {
            inner.set(key, value.clone());
        }
        // The inner agent works for the same person. It is not in `start` and not shared, so nothing of it goes back.
        if let Some(user) = outer.get::<Value>(keys::HOSTED_USER)? {
            inner.set(keys::HOSTED_USER, user);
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
            if !end.contains_key(key) {
                // Another tool can change the value at the same time. Then its value stays.
                self.outer.remove_if(key, |now: &Value| now == before)?;
            }
        }
        for (key, value) in end {
            if is_shared(&key, &self.private) && self.start.get(&key) != Some(&value) {
                self.outer.set(&key, value);
            }
        }
        Ok(())
    }
}

/// The one rule for both directions.
fn is_shared(key: &str, private: &BTreeSet<String>) -> bool {
    keys::is_of_program(key) && !private.contains(key)
}

impl Drop for SharedState {
    fn drop(&mut self) {
        if let Err(error) = self.merge() {
            tracing::warn!(error = %log_text(&error), "the changes of an inner agent did not go back to its session");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Barrier;
    use std::thread;

    use super::*;

    /// Whoever comes first: a value that another tool sets stays.
    #[test]
    fn a_new_value_of_another_tool_is_never_removed() {
        // Large values, so that there is time between a look at the value and its end.
        let long = "x".repeat(2_000);
        let names: Vec<_> = (0..300).map(|number| format!("k{number}")).collect();
        for _ in 0..30 {
            let outer = Session::new();
            for name in &names {
                outer.set(name, long.clone());
            }
            let shared = SharedState::new(&outer, BTreeSet::new()).unwrap();
            for name in &names {
                shared.session().remove(name);
            }
            let start = Barrier::new(2);
            thread::scope(|scope| {
                scope.spawn(|| {
                    start.wait();
                    for name in &names {
                        outer.set(name, 2);
                    }
                });
                start.wait();
                shared.give_back().unwrap();
            });
            for name in &names {
                assert_eq!(outer.get(name).unwrap(), Some(2), "{name}");
            }
        }
    }
}
