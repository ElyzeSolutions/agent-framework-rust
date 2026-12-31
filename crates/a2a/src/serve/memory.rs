//! Tasks in memory, in the order of their owners.

use std::collections::{BTreeMap, VecDeque};
use std::ops::Bound;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use a2a::{A2AError, ListTasksRequest, ListTasksResponse, Task, TaskState};
use a2a_server::TaskStore;
use a2a_server::pagination::{resolve_page_offset, resolve_page_size};
use a2a_server::task_store::TaskVersion;

/// A store that finds the tasks of one owner without reading the ones of the others.
///
/// [`IsolatedTaskStore`](super::IsolatedTaskStore) puts the owner in front of the id of each task and of each conversation. So all
/// tasks of an owner have ids with the same start. A store with an index over the ids, for example one in a database, reads only
/// this range.
#[async_trait::async_trait]
pub trait OwnedTaskStore: TaskStore {
    /// The same as [`TaskStore::list`], for the tasks with an id that begins with `owner`.
    ///
    /// The numbers and the mark for the next page must count only these tasks: with other ones the caller learns that somebody else has
    /// tasks.
    async fn list_owned(
        &self,
        owner: &str,
        request: &ListTasksRequest,
    ) -> Result<ListTasksResponse, A2AError>;
}

/// Keeps tasks in memory. They are gone when the process ends.
///
/// The time for a list depends on the tasks of the caller and not on all tasks: they are in the order of their ids, and an id begins
/// with its owner.
///
/// ```
/// use std::sync::Arc;
///
/// use agent_framework_a2a::{IsolatedTaskStore, MemoryTaskStore};
///
/// let store = Arc::new(MemoryTaskStore::new().with_ended_limit(1000));
/// let of_alice = IsolatedTaskStore::indexed(store, "alice");
/// ```
#[derive(Default)]
pub struct MemoryTaskStore {
    tasks: Mutex<Tasks>,
    ended_limit: Option<usize>,
}

#[derive(Default)]
struct Tasks {
    by_id: BTreeMap<String, Entry>,
    /// The tasks that ended, the oldest one first. Without a limit it is empty.
    ended: VecDeque<String>,
}

struct Entry {
    task: Task,
    version: TaskVersion,
}

impl MemoryTaskStore {
    /// An empty store that keeps all tasks.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Keeps only this many tasks that ended, of all owners together. The one that ended first goes first. A task that still works always
    /// stays.
    #[must_use]
    pub fn with_ended_limit(mut self, limit: usize) -> Self {
        self.ended_limit = Some(limit);
        self
    }

    fn lock(&self) -> MutexGuard<'_, Tasks> {
        // Nothing can panic between two changes that belong together.
        self.tasks.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn list_from(
        &self,
        owner: &str,
        request: &ListTasksRequest,
    ) -> Result<ListTasksResponse, A2AError> {
        let start = resolve_page_offset(request.page_token.as_deref())?;
        let size = resolve_page_size(request.page_size);
        let tasks = self.lock();
        let range = (Bound::Included(owner), Bound::Unbounded);
        let range = tasks.by_id.range::<str, _>(range);
        let owned = range.take_while(|(id, _)| id.starts_with(owner));
        let fitting = owned
            .map(|(_, entry)| &entry.task)
            .filter(|task| fits(task, request));
        let mut total = 0;
        let mut page = Vec::new();
        for task in fitting {
            if total >= start && page.len() < size {
                page.push(short(task, request.history_length));
            }
            total += 1;
        }
        let end = start.saturating_add(size);
        Ok(ListTasksResponse {
            tasks: page,
            next_page_token: if end < total {
                end.to_string()
            } else {
                String::new()
            },
            page_size: number(size),
            total_size: number(total),
        })
    }
}

impl Tasks {
    /// Notes that a task ended, and forgets the oldest ones above the limit.
    fn retire(&mut self, id: String, limit: Option<usize>) {
        let Some(limit) = limit else {
            return;
        };
        self.ended.push_back(id);
        while self.ended.len() > limit {
            if let Some(oldest) = self.ended.pop_front() {
                self.by_id.remove(&oldest);
            }
        }
    }
}

#[async_trait::async_trait]
impl TaskStore for MemoryTaskStore {
    async fn create(&self, task: Task) -> Result<TaskVersion, A2AError> {
        let mut tasks = self.lock();
        if tasks.by_id.contains_key(&task.id) {
            return Err(A2AError::internal("The task exists already."));
        }
        let id = task.id.clone();
        let has_ended = task.status.state.is_terminal();
        tasks.by_id.insert(id.clone(), Entry { task, version: 1 });
        if has_ended {
            tasks.retire(id, self.ended_limit);
        }
        Ok(1)
    }

    /// A task that ended keeps its state. The same state again is good.
    async fn update(&self, task: Task) -> Result<TaskVersion, A2AError> {
        let mut tasks = self.lock();
        let Some(entry) = tasks.by_id.get_mut(&task.id) else {
            return Err(A2AError::task_not_found(&task.id));
        };
        let (old, new) = (&entry.task.status.state, &task.status.state);
        let had_ended = old.is_terminal();
        if had_ended && old != new {
            let text = format!("The task {} ended already as {old:?}.", task.id);
            return Err(A2AError::invalid_request(text));
        }
        let ends_now = !had_ended && new.is_terminal();
        let id = task.id.clone();
        entry.version += 1;
        entry.task = task;
        let version = entry.version;
        if ends_now {
            tasks.retire(id, self.ended_limit);
        }
        Ok(version)
    }

    async fn get(&self, task_id: &str) -> Result<Option<Task>, A2AError> {
        let tasks = self.lock();
        Ok(tasks.by_id.get(task_id).map(|entry| entry.task.clone()))
    }

    async fn list(&self, request: &ListTasksRequest) -> Result<ListTasksResponse, A2AError> {
        self.list_from("", request)
    }

    /// The look and the change happen in one step, so of two callers only one can cancel.
    async fn begin_cancel(&self, task_id: &str) -> Result<Task, A2AError> {
        let mut tasks = self.lock();
        let Some(entry) = tasks.by_id.get_mut(task_id) else {
            return Err(A2AError::task_not_found(task_id));
        };
        if entry.task.status.state.is_terminal() {
            return Err(A2AError::task_not_cancelable(task_id));
        }
        entry.version += 1;
        entry.task.status.state = TaskState::Canceled;
        entry.task.status.timestamp = Some(SystemTime::now().into());
        let task = entry.task.clone();
        tasks.retire(task_id.to_owned(), self.ended_limit);
        Ok(task)
    }
}

#[async_trait::async_trait]
impl OwnedTaskStore for MemoryTaskStore {
    async fn list_owned(
        &self,
        owner: &str,
        request: &ListTasksRequest,
    ) -> Result<ListTasksResponse, A2AError> {
        self.list_from(owner, request)
    }
}

fn fits(task: &Task, request: &ListTasksRequest) -> bool {
    let is_context = |id: &String| *id == task.context_id;
    let is_state = |state: &TaskState| *state == task.status.state;
    request.context_id.as_ref().is_none_or(is_context)
        && request.status.as_ref().is_none_or(is_state)
        // A task without a time is never new enough.
        && request
            .status_timestamp_after
            .is_none_or(|after| task.status.timestamp.is_some_and(|time| time >= after))
}

/// The task with the last messages of its history only.
fn short(task: &Task, history_length: Option<i32>) -> Task {
    let mut task = task.clone();
    if let (Some(keep), Some(history)) = (history_length, &mut task.history) {
        // A negative number is the same as 0.
        let keep = usize::try_from(keep).unwrap_or_default();
        history.drain(..history.len().saturating_sub(keep));
    }
    task
}

/// A number as the protocol has it.
pub(super) fn number(count: usize) -> i32 {
    i32::try_from(count).unwrap_or(i32::MAX)
}
