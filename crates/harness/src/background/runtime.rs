//! The tasks that this process has.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::Session;
use agent_framework_core::types::Result;
use tokio::sync::watch;

use super::execution::Execution;
use super::state::{BackgroundTaskInfo, BackgroundTaskStatus, TaskState};

/// The running tasks and their results, for all sessions of a program.
///
/// A provider makes its own. A program that builds its agents for each request keeps one of these and gives it to each provider with
/// [`with_tasks`](super::BackgroundAgentsProvider::with_tasks), because the tasks stop when the last copy goes away. Two agents that work
/// with one session share it too, so each one can wait for the tasks of the other one.
#[derive(Clone, Default)]
pub struct BackgroundTasks(Arc<Mutex<Runtimes>>);

/// A session has tasks for each provider.
type Key = (Arc<str>, String);

#[derive(Default)]
struct Runtimes {
    by_session: BTreeMap<Key, Arc<Runtime>>,
    /// The size at which the next look for unused entries is worth its time.
    clean_at: usize,
}

impl fmt::Debug for BackgroundTasks {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sessions = self.lock().by_session.len();
        f.debug_struct("BackgroundTasks")
            .field("sessions", &sessions)
            .finish()
    }
}

impl BackgroundTasks {
    /// No tasks.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, Runtimes> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The tasks of a session. After a release there is a new, empty place for them.
    pub(super) fn open(&self, provider: &Arc<str>, session: &Session) -> Arc<Runtime> {
        let mut runtimes = self.lock();
        let key = (Arc::clone(provider), session.id().to_owned());
        if let Some(runtime) = runtimes.by_session.get(&key)
            && !runtime.lock().is_closed
        {
            return Arc::clone(runtime);
        }
        let runtimes = &mut *runtimes;
        if runtimes.by_session.len() >= runtimes.clean_at {
            // An entry that no run uses and that has no task is worth nothing.
            runtimes
                .by_session
                .retain(|_, it| Arc::strong_count(it) > 1 || !it.lock().tracked.is_empty());
            runtimes.clean_at = (2 * runtimes.by_session.len()).max(16);
        }
        let runtime = Arc::new(Runtime::default());
        runtimes.by_session.insert(key, Arc::clone(&runtime));
        runtime
    }

    /// The tasks of a session, when it has a place for them.
    pub(super) fn find(&self, provider: &Arc<str>, session: &Session) -> Option<Arc<Runtime>> {
        let key = (Arc::clone(provider), session.id().to_owned());
        self.lock().by_session.get(&key).cloned()
    }

    /// Forgets the place of a session. A newer one stays.
    pub(super) fn forget(&self, provider: &Arc<str>, session: &Session, runtime: &Arc<Runtime>) {
        let key = (Arc::clone(provider), session.id().to_owned());
        let mut runtimes = self.lock();
        let is_same = |it: &Arc<Runtime>| Arc::ptr_eq(it, runtime);
        if runtimes.by_session.get(&key).is_some_and(is_same) {
            runtimes.by_session.remove(&key);
        }
    }
}

/// The tasks of one session for one provider.
///
/// Each change holds the lock from its first look to its last write, also over the write into the session. So two calls at the same time
/// see each other whole. The session has its own lock, which is always the inner one.
pub(super) struct Runtime {
    tasks: Mutex<Tasks>,
    /// True when a release is over.
    pub(super) released: watch::Sender<bool>,
}

impl Default for Runtime {
    fn default() -> Self {
        Self {
            tasks: Mutex::default(),
            released: watch::Sender::new(false),
        }
    }
}

#[derive(Default)]
pub(super) struct Tasks {
    /// The last run of each task. It stays after its end: a program can load an older copy of the session, and that one still needs the
    /// answer.
    pub(super) tracked: BTreeMap<i64, Tracked>,
    /// One more than the highest number that a task had here.
    pub(super) next_id: i64,
    /// Nothing new starts here.
    pub(super) is_closed: bool,
}

pub(super) struct Tracked {
    pub(super) execution: Arc<Execution>,
    /// The conversation of the agent.
    pub(super) session: Session,
}

impl Runtime {
    pub(super) fn lock(&self) -> MutexGuard<'_, Tasks> {
        self.tasks.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Tasks {
    /// The run that an entry is about. Another run of the same task is not it.
    pub(super) fn execution(&self, info: &BackgroundTaskInfo) -> Option<&Arc<Execution>> {
        let tracked = self.tracked.get(&info.id)?;
        let is_same = info.execution_id.as_deref() == Some(tracked.execution.id());
        is_same.then_some(&tracked.execution)
    }

    pub(super) fn running(&self) -> impl Iterator<Item = &Arc<Execution>> {
        let all = self.tracked.values().map(|tracked| &tracked.execution);
        all.filter(|execution| execution.is_running())
    }

    /// What the session must know now. Nothing means that the entry is right.
    ///
    /// "Lost" can be wrong: another agent with the same session, but without these tasks, says it. Who has the task corrects it.
    fn correction(&self, info: &BackgroundTaskInfo) -> Option<BackgroundTaskInfo> {
        let is_running = match info.status {
            BackgroundTaskStatus::Running => true,
            BackgroundTaskStatus::Lost => false,
            BackgroundTaskStatus::Completed | BackgroundTaskStatus::Failed => return None,
        };
        let mut right = info.clone();
        match self.execution(info).map(|execution| execution.outcome()) {
            Some(Some(outcome)) => right.end(&outcome),
            Some(None) if !is_running => right.status = BackgroundTaskStatus::Running,
            None if is_running => right.status = BackgroundTaskStatus::Lost,
            _ => return None,
        }
        Some(right)
    }

    /// Writes the state of each task into the session, and gives all of them. The session changes only when there is something new.
    pub(super) fn refresh(&self, session: &Session, key: &str) -> Result<Vec<BackgroundTaskInfo>> {
        let tasks = session.read(key, |state: Option<&TaskState>| {
            let tasks = &state?.tasks;
            let is_right = tasks.iter().all(|info| self.correction(info).is_none());
            is_right.then(|| tasks.clone())
        })?;
        if let Some(tasks) = tasks {
            return Ok(tasks);
        }
        session.update(key, |state: &mut TaskState| {
            for info in &mut state.tasks {
                if let Some(right) = self.correction(info) {
                    *info = right;
                }
            }
            state.tasks.clone()
        })
    }
}

/// The entries as the session has them. A run that ended since the last look is still "running" there.
pub(super) fn entries(session: &Session, key: &str) -> Result<Vec<BackgroundTaskInfo>> {
    session.read(key, |state: Option<&TaskState>| {
        state.map_or_default(|state| state.tasks.clone())
    })
}
