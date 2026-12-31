//! Tasks of several callers in one store.

use std::sync::{Arc, Mutex};

use agent_framework_a2a::protocol::*;
use agent_framework_a2a::server::task_store::TaskVersion;
use agent_framework_a2a::server::{
    InMemoryTaskStore, RequestHandler as _, ServiceParams, TaskStore,
};
use agent_framework_a2a::{A2AExecutor, A2AServer, IsolatedTaskStore};

use crate::fake_agent::FakeAgent;
use crate::remote::task;

/// A store that writes down the ids that it gets.
#[derive(Clone, Default)]
pub struct Spy {
    pub seen: Arc<Mutex<Vec<String>>>,
    inner: Arc<InMemoryTaskStore>,
}

impl Spy {
    fn note(&self, text: impl Into<String>) {
        self.seen.lock().unwrap().push(text.into());
    }

    pub fn seen(&self) -> Vec<String> {
        std::mem::take(&mut *self.seen.lock().unwrap())
    }

    fn of(&self, caller: &str) -> IsolatedTaskStore {
        IsolatedTaskStore::new(Arc::new(self.clone()), caller)
    }
}

#[async_trait::async_trait]
impl TaskStore for Spy {
    async fn create(&self, task: Task) -> Result<TaskVersion, A2AError> {
        self.note(format!("{} {}", task.id, task.context_id));
        self.inner.create(task).await
    }

    async fn update(&self, task: Task) -> Result<TaskVersion, A2AError> {
        self.note(format!("{} {}", task.id, task.context_id));
        self.inner.update(task).await
    }

    async fn get(&self, task_id: &str) -> Result<Option<Task>, A2AError> {
        self.note(task_id);
        self.inner.get(task_id).await
    }

    async fn list(&self, request: &ListTasksRequest) -> Result<ListTasksResponse, A2AError> {
        self.note(format!("{:?}", request.context_id));
        self.inner.list(request).await
    }

    async fn begin_cancel(&self, task_id: &str) -> Result<Task, A2AError> {
        self.note(task_id);
        self.inner.begin_cancel(task_id).await
    }
}

fn working(id: &str, context_id: &str) -> Task {
    task(id, context_id, TaskState::Working)
}

fn in_context(context_id: Option<&str>) -> ListTasksRequest {
    serde_json::from_value(serde_json::json!({"contextId": context_id})).unwrap()
}

#[tokio::test]
async fn get_task_async_scopes_task_id_with_isolation_key_async() {
    let spy = Spy::default();
    spy.of("alice").get("task-001").await.unwrap();
    assert_eq!(spy.seen(), ["alice::task-001"]);
}

#[tokio::test]
async fn save_task_async_scopes_task_id_and_context_id_with_isolation_key_async() {
    let spy = Spy::default();
    let store = spy.of("alice");
    store.create(working("task-001", "ctx-1")).await.unwrap();
    store.update(working("task-001", "ctx-1")).await.unwrap();
    assert_eq!(spy.seen(), ["alice::task-001 alice::ctx-1"; 2]);
}

#[tokio::test]
async fn get_task_async_unscopes_context_id_on_read_async() {
    let store = Spy::default().of("alice");
    store.create(working("task-001", "ctx-1")).await.unwrap();
    let found = store.get("task-001").await.unwrap().unwrap();
    assert_eq!((&*found.id, &*found.context_id), ("task-001", "ctx-1"));
}

#[tokio::test]
async fn get_task_async_different_tenants_get_different_scoped_ids_async() {
    let spy = Spy::default();
    let created = spy.of("alice").create(working("task-001", "ctx-1")).await;
    created.unwrap();
    assert!(spy.of("alice").get("task-001").await.unwrap().is_some());
    assert!(spy.of("bob").get("task-001").await.unwrap().is_none());
    assert!(spy.of("bob").begin_cancel("task-001").await.is_err());
}

#[tokio::test]
async fn list_tasks_async_scopes_context_id_filter_async() {
    let spy = Spy::default();
    let request = in_context(Some("ctx-1"));
    spy.of("alice").list(&request).await.unwrap();
    assert_eq!(spy.seen(), [r#"Some("alice::ctx-1")"#]);
}

#[tokio::test]
async fn list_tasks_async_null_context_id_does_not_scope_filter_async() {
    let spy = Spy::default();
    spy.of("alice").list(&in_context(None)).await.unwrap();
    assert_eq!(spy.seen(), ["None"]);
}

#[tokio::test]
async fn list_tasks_async_no_context_id_filter_excludes_other_tenants_tasks_async() {
    let spy = Spy::default();
    let created = spy.of("alice").create(working("alice-task", "ctx-1")).await;
    created.unwrap();
    let created = spy.of("bob").create(working("bob-task", "ctx-2")).await;
    created.unwrap();
    let list = spy.of("bob").list(&in_context(None)).await.unwrap();
    assert_eq!(list.tasks.len(), 1);
    assert_eq!(list.tasks[0].id, "bob-task");
    assert_eq!(list.tasks[0].context_id, "ctx-2");
    assert_eq!((list.page_size, list.total_size), (1, 1));
}

#[tokio::test]
async fn list_tasks_async_with_context_id_filter_returns_own_tasks_async() {
    let spy = Spy::default();
    let created = spy.of("alice").create(working("task-001", "ctx-1")).await;
    created.unwrap();
    let request = in_context(Some("ctx-1"));
    let of_alice = spy.of("alice").list(&request).await.unwrap();
    assert_eq!(of_alice.tasks[0].context_id, "ctx-1");
    let of_bob = spy.of("bob").list(&request).await.unwrap();
    assert_eq!(of_bob.tasks.len(), 0);
}

/// A server that reads a task for a caller with this name, or without a rule for names.
async fn read(spy: &Spy, caller: Option<&'static str>) -> Result<Task, A2AError> {
    let executor = A2AExecutor::builder(FakeAgent::saying("Hi"))
        .build()
        .unwrap();
    let mut server = A2AServer::builder(executor).task_store(Arc::new(spy.clone()));
    if let Some(caller) = caller {
        server = server.isolate_by(move |_| Ok(caller.to_owned()));
    }
    let request = GetTaskRequest {
        id: "task-001".to_owned(),
        history_length: None,
        tenant: None,
    };
    server
        .build()
        .get_task(&ServiceParams::new(), request)
        .await
}

#[tokio::test]
async fn get_task_async_strict_mode_null_key_throws_async() {
    let spy = Spy::default();
    let error = read(&spy, Some("")).await.unwrap_err();
    assert_eq!(
        error.message,
        "Agent isolation key is required but was not provided."
    );
    assert_eq!(spy.seen().len(), 0);
}

#[tokio::test]
async fn get_task_async_no_key_provider_non_strict_passes_through_async() {
    let spy = Spy::default();
    read(&spy, None).await.unwrap_err();
    assert_eq!(spy.seen(), ["task-001"]);
}

#[tokio::test]
async fn get_task_async_escapes_colons_in_isolation_key_async() {
    let spy = Spy::default();
    spy.of("tenant:sub").get("task-001").await.unwrap();
    assert_eq!(spy.seen(), [r"tenant\:sub::task-001"]);
}

#[tokio::test]
async fn get_task_async_escapes_backslashes_in_isolation_key_async() {
    let spy = Spy::default();
    spy.of(r"domain\user").get("task-001").await.unwrap();
    assert_eq!(spy.seen(), [r"domain\\user::task-001"]);
}
