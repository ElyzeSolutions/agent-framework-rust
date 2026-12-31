//! Tasks of several callers in one store.

use std::sync::Arc;

use a2a::{A2AError, ListTasksRequest, ListTasksResponse, Task, error_code};
use a2a_server::TaskStore;
use a2a_server::task_store::TaskVersion;

use super::isolation::{prefix, scoped};

/// One caller's view of a store.
///
/// The store sees each id of a task and of a conversation with the caller in front of it. The caller sees only its own tasks, with
/// the ids that it knows.
#[derive(Clone)]
pub struct IsolatedTaskStore {
    store: Arc<dyn TaskStore>,
    /// Without a caller the store is as it is.
    caller: Option<String>,
}

impl IsolatedTaskStore {
    /// The view of a caller. Take its name from the sign-in, never from the message.
    pub fn new(store: Arc<dyn TaskStore>, caller: impl Into<String>) -> Self {
        let caller = Some(caller.into());
        Self { store, caller }
    }

    pub(super) fn for_caller(store: Arc<dyn TaskStore>, caller: Option<String>) -> Self {
        Self { store, caller }
    }

    fn scoped(&self, id: &str) -> String {
        scoped(id, self.caller.as_deref())
    }

    fn put_away(&self, mut task: Task) -> Task {
        task.id = self.scoped(&task.id);
        task.context_id = self.scoped(&task.context_id);
        task
    }

    /// The task as the caller knows it. There is none when it belongs to another caller.
    fn take_out(&self, mut task: Task) -> Option<Task> {
        if let Some(caller) = &self.caller {
            let prefix = prefix(caller);
            task.id = task.id.strip_prefix(&prefix)?.to_owned();
            task.context_id = task.context_id.strip_prefix(&prefix)?.to_owned();
        }
        Some(task)
    }

    /// An error of the store can name the id that only the store knows.
    fn failed(&self, error: A2AError, id: &str) -> A2AError {
        match error.code {
            _ if self.caller.is_none() => error,
            error_code::TASK_NOT_FOUND => A2AError::task_not_found(id),
            error_code::TASK_NOT_CANCELABLE => A2AError::task_not_cancelable(id),
            code => A2AError::new(code, error.message.replace(&self.scoped(id), id)),
        }
    }
}

#[async_trait::async_trait]
impl TaskStore for IsolatedTaskStore {
    async fn create(&self, task: Task) -> Result<TaskVersion, A2AError> {
        let id = task.id.clone();
        let created = self.store.create(self.put_away(task)).await;
        created.map_err(|error| self.failed(error, &id))
    }

    async fn update(&self, task: Task) -> Result<TaskVersion, A2AError> {
        let id = task.id.clone();
        let updated = self.store.update(self.put_away(task)).await;
        updated.map_err(|error| self.failed(error, &id))
    }

    async fn get(&self, task_id: &str) -> Result<Option<Task>, A2AError> {
        let found = self.store.get(&self.scoped(task_id)).await;
        let found = found.map_err(|error| self.failed(error, task_id))?;
        Ok(found.and_then(|task| self.take_out(task)))
    }

    /// A page can have fewer tasks than it could, because the store does not know the callers.
    async fn list(&self, request: &ListTasksRequest) -> Result<ListTasksResponse, A2AError> {
        if self.caller.is_none() {
            return self.store.list(request).await;
        }
        let mut request = request.clone();
        let context_id = request.context_id.filter(|id| !id.is_empty());
        let is_one_context = context_id.is_some();
        request.context_id = context_id.map(|id| self.scoped(&id));
        let mut response = self.store.list(&request).await?;
        let tasks = std::mem::take(&mut response.tasks);
        response.tasks = tasks
            .into_iter()
            .filter_map(|task| self.take_out(task))
            .collect();
        let count = i32::try_from(response.tasks.len()).unwrap_or(i32::MAX);
        response.page_size = count;
        if !is_one_context {
            // The number of the store counts the tasks of all callers, and that is a secret of the others.
            response.total_size = count;
        }
        Ok(response)
    }

    async fn begin_cancel(&self, task_id: &str) -> Result<Task, A2AError> {
        let begun = self.store.begin_cancel(&self.scoped(task_id)).await;
        let task = begun.map_err(|error| self.failed(error, task_id))?;
        self.take_out(task)
            .ok_or_else(|| A2AError::task_not_found(task_id))
    }
}
