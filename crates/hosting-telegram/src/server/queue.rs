//! Counts the messages of each conversation that run or wait.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_agent::SessionKey;

type Counts = Arc<Mutex<HashMap<SessionKey, usize>>>;

#[derive(Default)]
pub(super) struct Queue(Counts);

/// A place in the queue. The drop gives it back.
pub(super) struct Waiting {
    key: SessionKey,
    counts: Counts,
}

fn lock(counts: &Counts) -> MutexGuard<'_, HashMap<SessionKey, usize>> {
    counts.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Queue {
    /// A place, when this conversation has fewer than `most`.
    pub(super) fn enter(&self, key: &SessionKey, most: usize) -> Option<Waiting> {
        let mut counts = lock(&self.0);
        let count = counts.entry(key.clone()).or_default();
        if *count >= most {
            return None;
        }
        *count += 1;
        Some(Waiting {
            key: key.clone(),
            counts: Arc::clone(&self.0),
        })
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        let mut counts = lock(&self.counts);
        if let Some(count) = counts.get_mut(&self.key) {
            *count -= 1;
            if *count == 0 {
                counts.remove(&self.key);
            }
        }
    }
}
