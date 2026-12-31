//! The tasks that this process works on now.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_a2a::protocol::TaskState;
use agent_framework_core::StopToken;
use agent_framework_foundry_hosting::CallId;
use tokio::sync::watch;

/// The owner and the id of a task.
type Key = (String, String);

#[derive(Default)]
pub(crate) struct Runs(Mutex<HashMap<Key, Arc<Run>>>);

/// The work on one task. Only the work writes the task, also when the caller cancels it, so its writes never cross.
pub(crate) struct Run {
    pub(crate) stop: StopToken,
    state: Mutex<State>,
    /// How many events are in the store, and whether the work is over.
    progress: watch::Sender<(usize, bool)>,
}

struct State {
    call: Option<CallId>,
    known: Known,
    is_canceled: bool,
}

/// What the work knows about its task in the store.
#[derive(Clone)]
pub(crate) enum Known {
    Nothing,
    /// The mark and the state of the last write.
    At(String, TaskState),
    /// Somebody else wrote it. This work may not write any more.
    Lost,
}

/// The entry of a run, until it is dropped.
#[must_use = "the run leaves the list when this value is dropped"]
pub(crate) struct RunGuard {
    runs: Arc<Runs>,
    key: Key,
    run: Arc<Run>,
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Runs {
    pub(crate) fn enter(self: &Arc<Self>, owner: &str, task_id: &str, run: &Arc<Run>) -> RunGuard {
        let key = (owner.to_owned(), task_id.to_owned());
        lock(&self.0).insert(key.clone(), Arc::clone(run));
        RunGuard {
            runs: Arc::clone(self),
            key,
            run: Arc::clone(run),
        }
    }

    pub(crate) fn get(&self, owner: &str, task_id: &str) -> Option<Arc<Run>> {
        let key = (owner.to_owned(), task_id.to_owned());
        lock(&self.0).get(&key).cloned()
    }
}

impl RunGuard {
    /// Says that this number of events is in the store.
    pub(crate) fn saved(&self, events: usize) {
        self.run.progress.send_modify(|(saved, _)| *saved = events);
    }
}

impl Drop for RunGuard {
    fn drop(&mut self) {
        let mut runs = lock(&self.runs.0);
        if runs
            .get(&self.key)
            .is_some_and(|run| Arc::ptr_eq(run, &self.run))
        {
            runs.remove(&self.key);
        }
        drop(runs);
        self.run
            .progress
            .send_modify(|(_, is_over)| *is_over = true);
    }
}

impl Run {
    pub(crate) fn new(call: Option<CallId>, known: Known) -> Self {
        let state = State {
            call,
            known,
            is_canceled: false,
        };
        Self {
            stop: StopToken::new(),
            state: Mutex::new(state),
            progress: watch::Sender::new((0, false)),
        }
    }

    /// The last call that asked for something from this run. Its writes use it.
    pub(crate) fn call(&self) -> Option<CallId> {
        lock(&self.state).call.clone()
    }

    pub(crate) fn known(&self) -> Known {
        lock(&self.state).known.clone()
    }

    pub(crate) fn learn(&self, known: Known) {
        lock(&self.state).known = known;
    }

    /// Stops the run for the caller. The run saves what it did, and then the task is canceled.
    pub(crate) fn cancel(&self, call: Option<CallId>) {
        let mut state = lock(&self.state);
        state.is_canceled = true;
        state.call = call;
        drop(state);
        self.stop.stop("the caller canceled the task");
    }

    pub(crate) fn is_canceled(&self) -> bool {
        lock(&self.state).is_canceled
    }

    /// Waits until this number of events is in the store, or the run is over.
    pub(crate) async fn until_saved(&self, events: usize) {
        let mut progress = self.progress.subscribe();
        let is_there = |(saved, is_over): &(usize, bool)| *saved >= events || *is_over;
        // It fails only without a sender, and there is one in `self`.
        let _ = progress.wait_for(is_there).await;
    }

    /// Waits until the run is over and its last event is in the store.
    pub(crate) async fn until_over(&self) {
        self.until_saved(usize::MAX).await;
    }
}
