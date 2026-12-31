//! Names what an agent remembers itself.

use std::cell::RefCell;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::Agent;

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

thread_local! {
    /// The agents that a search on this thread is in now.
    static OPEN: RefCell<Vec<*const ()>> = const { RefCell::new(Vec::new()) };
}

/// The names of an agent behind a tool. Two agents can have each other as a tool: an agent that the search is in already gives nothing,
/// because its names come from the outer step.
pub(crate) fn of_inner(agent: &Arc<dyn Agent>) -> Vec<StateId> {
    /// Ends the step, also after a panic.
    struct Step;

    impl Drop for Step {
        fn drop(&mut self) {
            OPEN.with_borrow_mut(Vec::pop);
        }
    }

    let place = Arc::as_ptr(agent).cast();
    let is_new = OPEN.with_borrow_mut(|open| {
        let is_new = !open.contains(&place);
        if is_new {
            open.push(place);
        }
        is_new
    });
    if !is_new {
        return Vec::new();
    }
    let _step = Step;
    agent.state_ids()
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
