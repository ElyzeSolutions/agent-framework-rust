//! Tasks in memory, in the order of their owners.

use std::collections::BTreeMap;
use std::ops::Bound;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use a2a::{A2AError, ListTasksRequest, ListTasksResponse, Task, TaskState};
use a2a_server::TaskStore;
use a2a_server::pagination::{resolve_page_offset, resolve_page_size};
use a2a_server::task_store::TaskVersion;

use super::pace::json_bytes;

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
    byte_limit: Option<usize>,
}

#[derive(Default)]
struct Tasks {
    by_id: BTreeMap<String, Entry>,
    /// The tasks that nobody works on, in the order in which they go: first the ones that ended, the oldest one first.
    resting: BTreeMap<Place, String>,
    /// How many of them ended.
    ended: usize,
    /// The bytes of the resting tasks.
    bytes: usize,
    last_place: u64,
}

/// Whether the task waits for an answer, and its number in the order of the coming.
type Place = (bool, u64);

struct Entry {
    task: Task,
    version: TaskVersion,
    /// The place and the bytes of a resting task.
    rest: Option<(Place, usize)>,
}

impl Entry {
    /// Whether the task waits for an answer. `None`: somebody works on it.
    fn waits(&self) -> Option<bool> {
        match &self.task.status.state {
            TaskState::InputRequired | TaskState::AuthRequired => Some(true),
            state => state.is_terminal().then_some(false),
        }
    }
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

    /// Limits the bytes of the JSON of all tasks that ended or that wait for an answer or a login, of all owners together. Above it, the
    /// one that ended first goes first. When none of these is left, the one goes that waits for the longest time: its caller then gets
    /// the error for an unknown task.
    ///
    /// A task that still works always stays and does not count. The last task that came to rest stays too, also when it is larger than
    /// the limit, so its caller can read it. It goes with the next one.
    #[must_use]
    pub fn with_byte_limit(mut self, limit: usize) -> Self {
        self.byte_limit = Some(limit);
        self
    }

    fn settle(&self, tasks: &mut Tasks, id: &str) {
        tasks.settle(id, self.byte_limit.is_some());
        while self.ended_limit.is_some_and(|limit| tasks.ended > limit) {
            tasks.forget_first(None);
        }
        while self.byte_limit.is_some_and(|limit| tasks.bytes > limit) {
            if !tasks.forget_first(Some(id)) {
                break;
            }
        }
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
    /// Notes whether a task rests now, after each change of it. A task that rested already in the same way keeps its place.
    fn settle(&mut self, id: &str, measures: bool) {
        let Some(entry) = self.by_id.get_mut(id) else {
            return;
        };
        let (waits, before) = (entry.waits(), entry.rest.take());
        if let Some((place, bytes)) = before {
            self.leave(place, bytes);
        }
        let Some(waits) = waits else {
            return;
        };
        let place = match before {
            Some((place, _)) if place.0 == waits => place,
            _ => {
                self.last_place += 1;
                (waits, self.last_place)
            }
        };
        let Some(entry) = self.by_id.get_mut(id) else {
            return;
        };
        let bytes = if measures { json_bytes(&entry.task) } else { 0 };
        entry.rest = Some((place, bytes));
        self.resting.insert(place, id.to_owned());
        self.ended += usize::from(!waits);
        self.bytes = self.bytes.saturating_add(bytes);
    }

    fn leave(&mut self, place: Place, bytes: usize) {
        self.resting.remove(&place);
        self.ended -= usize::from(!place.0);
        self.bytes = self.bytes.saturating_sub(bytes);
    }

    /// Forgets the resting task that goes first, but not the one with the id `but`. `false`: there is none.
    fn forget_first(&mut self, but: Option<&str>) -> bool {
        let mut ids = self.resting.values();
        let Some(id) = ids.find(|id| Some(id.as_str()) != but).cloned() else {
            return false;
        };
        let gone = self.by_id.remove(&id);
        if let Some((place, bytes)) = gone.and_then(|entry| entry.rest) {
            self.leave(place, bytes);
        }
        true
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
        let entry = Entry {
            task,
            version: 1,
            rest: None,
        };
        tasks.by_id.insert(id.clone(), entry);
        self.settle(&mut tasks, &id);
        Ok(1)
    }

    /// A task that ended keeps its state. The same state again is good.
    async fn update(&self, task: Task) -> Result<TaskVersion, A2AError> {
        let mut tasks = self.lock();
        let Some(entry) = tasks.by_id.get_mut(&task.id) else {
            return Err(A2AError::task_not_found(&task.id));
        };
        let (old, new) = (&entry.task.status.state, &task.status.state);
        if old.is_terminal() && old != new {
            let text = format!("The task {} ended already as {old:?}.", task.id);
            return Err(A2AError::invalid_request(text));
        }
        let id = task.id.clone();
        entry.version += 1;
        entry.task = task;
        let version = entry.version;
        self.settle(&mut tasks, &id);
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
        self.settle(&mut tasks, task_id);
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
