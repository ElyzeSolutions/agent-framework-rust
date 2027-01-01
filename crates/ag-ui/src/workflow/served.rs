//! The instances of a workflow, and to whom their open questions belong.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use agent_framework_core::telemetry::log_text;
use agent_framework_core::types::Result;
use agent_framework_core::{Clock, SystemClock};
use agent_framework_workflows::Workflow;
use tokio::sync::OwnedMutexGuard;

/// A thread that nobody used for this time is forgotten.
const UNUSED: Duration = Duration::from_hours(7 * 24);
/// The most threads of one scope. The one that was not used for the longest time goes first.
const MOST_THREADS: usize = 1_000;
/// The most threads of all scopes together. A workflow in memory has no size that could be measured, so only the number counts.
const MOST_OF_ALL: usize = 10_000;

/// The thread that got a question. Also an id that the server made counts, because the client got it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct Thread {
    pub(super) scope: Option<String>,
    pub(super) id: String,
}

/// One instance of a workflow. It has one run at a time.
pub(super) struct Served {
    pub(super) workflow: Workflow,
    /// Who got each open question.
    owners: Mutex<HashMap<String, Thread>>,
    turn: Arc<tokio::sync::Mutex<()>>,
    /// The thread of a run that began and did not come to its end.
    running: Mutex<Option<Thread>>,
}

impl Served {
    pub(super) fn new(workflow: Workflow) -> Self {
        Self {
            workflow,
            owners: Mutex::default(),
            turn: Arc::default(),
            running: Mutex::default(),
        }
    }

    /// Takes the instance for one run. `None` while another run has it.
    pub(super) fn take(self: &Arc<Self>) -> Option<Turn> {
        let lock = Arc::clone(&self.turn).try_lock_owned().ok()?;
        let cut = self
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let turn = Turn {
            served: Arc::clone(self),
            _lock: lock,
            was_cut: cut.is_some(),
        };
        if let Some(thread) = cut {
            turn.forget_messages();
            // The run can have asked something that nobody has read. Without an owner nobody could ever answer it.
            for request in self.workflow.open_requests() {
                turn.owners()
                    .entry(request.request_id)
                    .or_insert_with(|| thread.clone());
            }
        }
        Some(turn)
    }
}

/// The right to run the instance. When it is dropped between [`begin`](Self::begin) and [`finish`](Self::finish), the next run
/// knows that this one stopped in the middle.
#[must_use = "the next run starts when this value is dropped"]
pub(super) struct Turn {
    served: Arc<Served>,
    _lock: OwnedMutexGuard<()>,
    was_cut: bool,
}

impl Turn {
    pub(super) fn workflow(&self) -> &Workflow {
        &self.served.workflow
    }

    fn owners(&self) -> MutexGuard<'_, HashMap<String, Thread>> {
        let owners = &self.served.owners;
        owners.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Did the reader of the last run go away in the middle? Then nobody may have seen its questions.
    pub(super) const fn was_cut(&self) -> bool {
        self.was_cut
    }

    /// Does the open question belong to this thread? A question that the program itself asked belongs to nobody, and only a program without
    /// people can answer it.
    pub(super) fn owns(&self, request_id: &str, thread: &Thread, is_nobody: bool) -> bool {
        let owners = self.owners();
        owners
            .get(request_id)
            .map_or(is_nobody, |owner| owner == thread)
    }

    /// Writes down who got a question. It must be there before anybody sees the question.
    pub(super) fn give(&self, request_id: &str, thread: &Thread) {
        self.owners().insert(request_id.to_owned(), thread.clone());
    }

    /// The workflow works for this thread from now on.
    pub(super) fn begin(&self, thread: &Thread) {
        self.set_running(Some(thread.clone()));
    }

    /// The end of the run. Closed questions belong to nobody.
    pub(super) fn finish(self, has_failed: bool) {
        if has_failed {
            self.forget_messages();
        }
        let open = self.workflow().open_requests();
        let ids: HashSet<String> = open.into_iter().map(|one| one.request_id).collect();
        self.owners().retain(|id, _| ids.contains(id));
        self.set_running(None);
    }

    fn set_running(&self, thread: Option<Thread>) {
        let running = &self.served.running;
        *running.lock().unwrap_or_else(PoisonError::into_inner) = thread;
    }

    /// Messages of a run without an end. The workflow refuses a new message while they wait, so the thread could never go on.
    fn forget_messages(&self) {
        if let Err(error) = self.workflow().forget_messages() {
            tracing::warn!(error = %log_text(&error), "the rest of a stopped run stays in the workflow");
        }
    }
}

type Build = dyn Fn(&str) -> Result<Workflow> + Send + Sync;

/// An own instance for each thread of each scope.
pub(super) struct Threads {
    build: Box<Build>,
    clock: Arc<dyn Clock>,
    known: Mutex<HashMap<Thread, Entry>>,
}

struct Entry {
    served: Arc<Served>,
    used: Instant,
}

impl Entry {
    /// Nobody runs it now.
    fn is_free(&self) -> bool {
        Arc::strong_count(&self.served) == 1
    }
}

impl Threads {
    pub(super) fn new(build: impl Fn(&str) -> Result<Workflow> + Send + Sync + 'static) -> Self {
        Self {
            build: Box::new(build),
            clock: Arc::new(SystemClock),
            known: Mutex::default(),
        }
    }

    pub(super) fn set_clock(&mut self, clock: Arc<dyn Clock>) {
        self.clock = clock;
    }

    fn known(&self) -> MutexGuard<'_, HashMap<Thread, Entry>> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The instance of a thread. The first request makes it. `None`: there is no place, and all instances that could
    /// go are at work.
    pub(super) fn get(&self, thread: &Thread) -> Result<Option<Arc<Served>>> {
        let now = self.clock.now();
        let is_old =
            |entry: &Entry| entry.is_free() && now.saturating_duration_since(entry.used) >= UNUSED;
        let mut known = self.known();
        if let Some(entry) = known.get_mut(thread).filter(|entry| !is_old(entry)) {
            entry.used = now;
            return Ok(Some(Arc::clone(&entry.served)));
        }
        known.retain(|_, entry| !is_old(entry));
        let Some(surplus) = surplus(&known, thread.scope.as_deref(), MOST_THREADS, MOST_OF_ALL)
        else {
            return Ok(None);
        };
        // First the new one: when it cannot be built, nobody loses a workflow for it.
        let served = Arc::new(Served::new((self.build)(&thread.id)?));
        for one in &surplus {
            known.remove(one);
        }
        let entry = Entry {
            served: Arc::clone(&served),
            used: now,
        };
        known.insert(thread.clone(), entry);
        Ok(Some(served))
    }

    /// Forgets a thread in one scope, or in all of them.
    pub(super) fn forget(&self, thread_id: &str, scope: Option<&str>) {
        self.known().retain(|thread, _| {
            thread.id != thread_id
                || scope.is_some_and(|scope| thread.scope.as_deref() != Some(scope))
        });
    }

    pub(super) fn forget_all(&self) {
        self.known().clear();
    }
}

/// The threads that must go before one more has a place in this scope, the oldest first. `None`: too many of them are at work.
///
/// When only the place for all scopes is full, the scope with the most threads loses its oldest one that is free.
fn surplus(
    known: &HashMap<Thread, Entry>,
    scope: Option<&str>,
    most: usize,
    most_of_all: usize,
) -> Option<Vec<Thread>> {
    let in_scope = known
        .iter()
        .filter(|(one, _)| one.scope.as_deref() == scope);
    let too_many = (in_scope.clone().count() + 1).saturating_sub(most);
    if too_many == 0 {
        if known.len() < most_of_all {
            return Some(Vec::new());
        }
        let mut counts: HashMap<Option<&str>, usize> = HashMap::new();
        for thread in known.keys() {
            *counts.entry(thread.scope.as_deref()).or_default() += 1;
        }
        let free = known.iter().filter(|(_, entry)| entry.is_free());
        let (thread, _) = free.max_by_key(|(thread, entry)| {
            let count = counts.get(&thread.scope.as_deref()).copied();
            (count, Reverse(entry.used))
        })?;
        return Some(vec![thread.clone()]);
    }
    let mut free: Vec<_> = in_scope.filter(|(_, entry)| entry.is_free()).collect();
    if free.len() < too_many {
        return None;
    }
    free.sort_unstable_by_key(|(_, entry)| entry.used);
    let oldest = free.into_iter().take(too_many);
    Some(oldest.map(|(thread, _)| thread.clone()).collect())
}

#[cfg(test)]
mod tests {
    use agent_framework_workflows::{Context, Executor, WorkflowBuilder};

    use super::*;

    fn workflow() -> Result<Workflow> {
        let quiet = Executor::function("quiet", |_: String, _: Context| async { Ok(()) })?;
        WorkflowBuilder::new(&quiet).build()
    }

    fn thread(scope: &str, id: &str) -> Thread {
        Thread {
            scope: Some(scope.to_owned()),
            id: id.to_owned(),
        }
    }

    #[test]
    fn many_scopes_together_have_a_limit() {
        let start = Instant::now();
        let mut known = HashMap::new();
        for (age, (scope, id)) in [("ben", "1"), ("ana", "1"), ("ana", "2"), ("eva", "1")]
            .into_iter()
            .enumerate()
        {
            let entry = Entry {
                served: Arc::new(Served::new(workflow().unwrap())),
                used: start + Duration::from_secs(age as u64),
            };
            known.insert(thread(scope, id), entry);
        }
        let gone = |known: &HashMap<_, _>, most| surplus(known, Some("leo"), 3, most);

        assert_eq!(gone(&known, 5), Some(Vec::new()));
        // Ana has the most, so her oldest one goes, and not the older one of ben.
        assert_eq!(gone(&known, 4), Some(vec![thread("ana", "1")]));

        let works = Arc::clone(&known[&thread("ana", "1")].served);
        assert_eq!(gone(&known, 4), Some(vec![thread("ana", "2")]));
        let others: Vec<_> = known.values().map(|one| Arc::clone(&one.served)).collect();
        assert_eq!(gone(&known, 4), None);
        drop((works, others));
    }
}
