//! Stores that remember and that wait.

use std::sync::{Arc, Mutex};

use agent_framework_a2a::protocol::{
    A2AError, ListTasksRequest, ListTasksResponse, Task, TaskState,
};
use agent_framework_a2a::server::task_store::TaskVersion;
use agent_framework_a2a::server::{InMemoryTaskStore, TaskStore};
use agent_framework_core::BoxFuture;
use agent_framework_core::types::JsonMap;
use agent_framework_foundry_hosting::{
    CallId, KeyPage, MemoryStateStores, StateItem, StateStore, StateStores, StoreError,
    StoreErrorKind, StoreResult, WriteRule,
};
use tokio::sync::Semaphore;

/// The operation, the name of the store, and the call.
type Operation = (&'static str, String, Option<String>);
type Fault = dyn Fn(&str, &JsonMap) -> bool + Send + Sync;

/// State stores that remember with which call somebody used them. A clone is the same.
#[derive(Clone, Default)]
pub(crate) struct Recording {
    pub(crate) inner: MemoryStateStores,
    operations: Arc<Mutex<Vec<Operation>>>,
    fault: Arc<Mutex<Option<Arc<Fault>>>>,
}

impl Recording {
    /// The operations on tasks.
    pub(crate) fn of_tasks(&self) -> Vec<(&'static str, Option<String>)> {
        let all = self.operations.lock().unwrap();
        let tasks = all
            .iter()
            .filter(|(_, name, _)| name.starts_with("a2a/tasks/"));
        tasks.map(|(what, _, call)| (*what, call.clone())).collect()
    }

    pub(crate) fn has(&self, what: &'static str, call: &str) -> bool {
        self.of_tasks().contains(&(what, Some(call.to_owned())))
    }

    /// Each write for which this is true fails.
    pub(crate) fn fail_put(&self, fault: impl Fn(&str, &JsonMap) -> bool + Send + Sync + 'static) {
        *self.fault.lock().unwrap() = Some(Arc::new(fault));
    }
}

impl StateStores for Recording {
    fn open<'a>(
        &'a self,
        name: &'a str,
        call: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<Arc<dyn StateStore>>> {
        Box::pin(async move {
            let store = self.inner.open(name, call).await?;
            let (stores, name) = (self.clone(), name.to_owned());
            Ok(Arc::new(RecordingStore {
                stores,
                name,
                store,
            }) as Arc<dyn StateStore>)
        })
    }
}

struct RecordingStore {
    stores: Recording,
    name: String,
    store: Arc<dyn StateStore>,
}

impl RecordingStore {
    fn record(&self, what: &'static str, call: Option<&CallId>) {
        let call = call.map(|call| call.as_str().to_owned());
        let operation = (what, self.name.clone(), call);
        self.stores.operations.lock().unwrap().push(operation);
    }
}

impl StateStore for RecordingStore {
    fn get<'a>(
        &'a self,
        key: &'a str,
        call: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<Option<StateItem>>> {
        self.record("get", call);
        self.store.get(key, call)
    }

    fn put<'a>(
        &'a self,
        key: &'a str,
        value: JsonMap,
        rule: WriteRule<'a>,
        call: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<String>> {
        self.record("put", call);
        let fault = self.stores.fault.lock().unwrap().clone();
        if fault.is_some_and(|fault| fault(&self.name, &value)) {
            let error = StoreError::new(StoreErrorKind::Unavailable, "the store has a secret");
            return Box::pin(std::future::ready(Err(error)));
        }
        self.store.put(key, value, rule, call)
    }

    fn delete<'a>(
        &'a self,
        key: &'a str,
        etag: Option<&'a str>,
        call: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        self.record("delete", call);
        self.store.delete(key, etag, call)
    }

    fn keys<'a>(
        &'a self,
        after: Option<&'a str>,
        call: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<KeyPage>> {
        self.record("keys", call);
        self.store.keys(after, call)
    }
}

/// A store of the program in which the last write of a task waits for a sign. A clone is the same.
#[derive(Clone)]
pub(crate) struct Delayed {
    pub(crate) store: Arc<InMemoryTaskStore>,
    /// It has a permit when the last write waits.
    pub(crate) saving: Arc<Semaphore>,
    pub(crate) release: Arc<Semaphore>,
}

impl Delayed {
    pub(crate) fn new() -> Self {
        Self {
            store: Arc::default(),
            saving: Arc::new(Semaphore::new(0)),
            release: Arc::new(Semaphore::new(0)),
        }
    }
}

#[async_trait::async_trait]
impl TaskStore for Delayed {
    async fn create(&self, task: Task) -> Result<TaskVersion, A2AError> {
        self.store.create(task).await
    }

    async fn update(&self, task: Task) -> Result<TaskVersion, A2AError> {
        if task.status.state == TaskState::Completed {
            self.saving.add_permits(1);
            let _permit = self.release.acquire().await.unwrap();
        }
        self.store.update(task).await
    }

    async fn get(&self, task_id: &str) -> Result<Option<Task>, A2AError> {
        self.store.get(task_id).await
    }

    async fn list(&self, request: &ListTasksRequest) -> Result<ListTasksResponse, A2AError> {
        self.store.list(request).await
    }

    async fn begin_cancel(&self, task_id: &str) -> Result<Task, A2AError> {
        self.store.begin_cancel(task_id).await
    }
}
