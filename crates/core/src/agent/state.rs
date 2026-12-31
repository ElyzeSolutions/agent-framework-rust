//! Names what an agent remembers itself.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Names one memory outside of a session, for example the one of a workflow. Copies name the same memory.
///
/// Who has such a memory makes the name one time and keeps it. A server compares names: two requests with the same one would share what
/// a person wrote.
#[derive(Clone, Default)]
pub struct StateId(Arc<AtomicBool>);

impl StateId {
    /// The name of a new memory.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes the memory for one request, for ever. False when somebody took it before.
    #[must_use]
    pub fn take(&self) -> bool {
        !self.0.swap(true, Ordering::AcqRel)
    }

    /// Takes all of them for one request. The same one can be in the list more than once: a request can use its memory in two places.
    #[must_use]
    pub fn take_all(ids: &[Self]) -> bool {
        let all = ids.iter().enumerate();
        // Each one is taken, also after a failure: nobody can use a part of them later.
        all.fold(true, |is_free, (place, id)| {
            ids.iter().take(place).any(|one| one == id) || id.take() && is_free
        })
    }
}

impl PartialEq for StateId {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for StateId {}

impl fmt::Debug for StateId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("StateId")
    }
}
