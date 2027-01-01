//! The store in memory with the tasks in the order of their owners.

use std::sync::{Arc, Mutex};

use agent_framework_a2a::protocol::{
    A2AError, ListTasksRequest, ListTasksResponse, Message, Part, Role, Task, TaskState,
};
use agent_framework_a2a::server::task_store::TaskVersion;
use agent_framework_a2a::server::{InMemoryTaskStore, TaskStore};
use agent_framework_a2a::{IsolatedTaskStore, MemoryTaskStore, OwnedTaskStore};
use serde_json::{Value, json};

use crate::remote::task;

fn request(fields: Value) -> ListTasksRequest {
    serde_json::from_value(fields).unwrap()
}

fn ids(list: &ListTasksResponse) -> Vec<&str> {
    list.tasks.iter().map(|task| &*task.id).collect()
}

/// The store of the SDK is the measure: the same calls give the same answers.
#[tokio::test]
async fn it_answers_as_the_store_of_the_sdk() {
    let ours = MemoryTaskStore::new().with_ended_limit(2);
    let theirs = InMemoryTaskStore::new().with_terminal_task_limit(2);
    let stores: [&dyn TaskStore; 2] = [&ours, &theirs];
    let kind = |error: A2AError| error.code;
    for store in stores {
        for number in 0..60 {
            let context = if number % 3 == 0 { "c1" } else { "c2" };
            let mut task = task(&format!("t{number:02}"), context, TaskState::Working);
            let says = |text: String| Message::new(Role::User, vec![Part::text(text)]);
            let history = (0..3).map(|at| Message {
                message_id: format!("m{at}"),
                ..says(format!("text {at}"))
            });
            task.history = Some(history.collect());
            if number % 2 == 0 {
                let time = json!(format!("2026-01-01T00:00:{number:02}Z"));
                task.status.timestamp = serde_json::from_value(time).unwrap();
            }
            assert_eq!(store.create(task).await.unwrap(), 1);
        }
        let again = store.create(task("t00", "c1", TaskState::Working)).await;
        again.unwrap_err();
    }
    let mut asked = vec![json!({}), json!({"pageSize": 0}), json!({"pageSize": 1000})];
    for token in ["", "0", "7", "58", "60", "99", "x", "-1"] {
        asked.push(json!({"pageToken": token, "pageSize": 7}));
        asked.push(json!({"pageToken": token, "contextId": "c1", "pageSize": 7}));
    }
    for keep in [-1, 0, 1, 2, 3, 9] {
        asked.push(json!({"historyLength": keep, "pageSize": 2}));
    }
    asked.push(json!({"statusTimestampAfter": "2026-01-01T00:00:20Z"}));
    asked.push(json!({"status": "TASK_STATE_WORKING", "contextId": "c2"}));
    asked.push(json!({"status": "TASK_STATE_COMPLETED"}));
    asked.push(json!({"contextId": "unknown"}));
    let compare = async |asked: &[Value]| {
        for fields in asked {
            let wanted = request(fields.clone());
            let [one, two] = stores.map(|store| store.list(&wanted));
            let (one, two) = (one.await, two.await);
            let text = |list: Result<ListTasksResponse, A2AError>| {
                list.map(|list| serde_json::to_value(list).unwrap())
                    .map_err(kind)
            };
            assert_eq!(text(one), text(two), "{fields}");
        }
    };
    compare(&asked).await;
    for store in stores {
        let of = |id: &str, state| task(id, "c1", state);
        for id in ["t05", "t04", "t03"] {
            store.update(of(id, TaskState::Completed)).await.unwrap();
        }
        // The one that ended first is gone. The others keep their state.
        assert!(store.get("t05").await.unwrap().is_none());
        assert_eq!(
            store.update(of("t04", TaskState::Completed)).await.unwrap(),
            3
        );
        store
            .update(of("t04", TaskState::Working))
            .await
            .unwrap_err();
        store
            .update(of("t99", TaskState::Working))
            .await
            .unwrap_err();
        store.begin_cancel("t04").await.unwrap_err();
        store.begin_cancel("t99").await.unwrap_err();
        let canceled = store.begin_cancel("t10").await.unwrap();
        assert_eq!(canceled.status.state, TaskState::Canceled);
        assert!(canceled.status.timestamp.is_some());
        store.begin_cancel("t10").await.unwrap_err();
    }
    compare(&[json!({"pageSize": 100, "status": "TASK_STATE_WORKING"})]).await;
}

/// An owner whose name is the start of another name gets nothing of it.
#[tokio::test]
async fn a_list_has_only_the_tasks_of_the_owner() {
    let store = Arc::new(MemoryTaskStore::new());
    let of = |caller: &str| IsolatedTaskStore::indexed(Arc::clone(&store) as _, caller);
    let owners = ["a", "a:", "a::b", "ab", "", "\u{e9}", "a\\"];
    for owner in owners {
        for number in 0..3 {
            let task = task(&format!("t{number}"), "ctx", TaskState::Working);
            of(owner).create(task).await.unwrap();
        }
    }
    for owner in owners {
        for fields in [json!({}), json!({"contextId": "ctx"})] {
            let list = of(owner).list(&request(fields)).await.unwrap();
            assert_eq!(ids(&list), ["t0", "t1", "t2"], "{owner}");
            assert_eq!(
                (list.total_size, &*list.next_page_token),
                (3, ""),
                "{owner}"
            );
        }
    }
    let list = of("nobody").list(&request(json!({}))).await.unwrap();
    assert_eq!((list.tasks.len(), list.total_size), (0, 0));
}

/// A store that knows its owners. Each call that would read the tasks of all is an error.
#[derive(Default)]
struct OnlyOwned {
    inner: MemoryTaskStore,
    asked: Mutex<Vec<(String, Option<String>)>>,
}

#[async_trait::async_trait]
impl TaskStore for OnlyOwned {
    async fn create(&self, task: Task) -> Result<TaskVersion, A2AError> {
        self.inner.create(task).await
    }

    async fn update(&self, task: Task) -> Result<TaskVersion, A2AError> {
        self.inner.update(task).await
    }

    async fn get(&self, task_id: &str) -> Result<Option<Task>, A2AError> {
        self.inner.get(task_id).await
    }

    async fn list(&self, _: &ListTasksRequest) -> Result<ListTasksResponse, A2AError> {
        Err(A2AError::internal("this reads the tasks of all owners"))
    }

    async fn begin_cancel(&self, task_id: &str) -> Result<Task, A2AError> {
        self.inner.begin_cancel(task_id).await
    }
}

#[async_trait::async_trait]
impl OwnedTaskStore for OnlyOwned {
    async fn list_owned(
        &self,
        owner: &str,
        request: &ListTasksRequest,
    ) -> Result<ListTasksResponse, A2AError> {
        let asked = (owner.to_owned(), request.page_token.clone());
        self.asked.lock().unwrap().push(asked);
        self.inner.list_owned(owner, request).await
    }
}

#[tokio::test]
async fn a_page_costs_one_question_for_one_owner() {
    let store = Arc::new(OnlyOwned::default());
    for (caller, count) in [("alice", 300), ("bob", 5)] {
        let own = IsolatedTaskStore::indexed(Arc::clone(&store) as _, caller);
        for number in 0..count {
            let task = task(&format!("t{number:03}"), "ctx", TaskState::Working);
            own.create(task).await.unwrap();
        }
    }
    let bob = IsolatedTaskStore::indexed(Arc::clone(&store) as _, "bob");
    let fields = json!({"pageSize": 2, "pageToken": "2"});
    let list = bob.list(&request(fields)).await.unwrap();
    assert_eq!(ids(&list), ["t002", "t003"]);
    assert_eq!((list.total_size, &*list.next_page_token), (5, "4"));
    let asked = store.asked.lock().unwrap().clone();
    assert_eq!(asked, [("bob::".to_owned(), Some("2".to_owned()))]);
}

/// A task whose history has this many letters.
fn long(id: &str, state: TaskState, length: usize) -> Task {
    let mut task = task(id, "c1", state);
    let text = Part::text("x".repeat(length));
    task.history = Some(vec![Message::new(Role::User, vec![text])]);
    task
}

#[tokio::test]
async fn the_tasks_that_rest_have_a_limit_in_bytes() {
    let store = MemoryTaskStore::new().with_byte_limit(100_000);
    let is_here = async |id: &str| store.get(id).await.unwrap().is_some();
    let create = async |id: &str, state, length| {
        store.create(long(id, state, length)).await.unwrap();
    };
    create("works", TaskState::Working, 200_000).await;
    create("asks", TaskState::InputRequired, 30_000).await;
    create("login", TaskState::AuthRequired, 30_000).await;
    create("old", TaskState::Completed, 30_000).await;
    create("new", TaskState::Completed, 30_000).await;
    // What ended goes before a question that waits.
    assert!(!is_here("old").await);
    assert!(is_here("new").await && is_here("asks").await);

    create("third", TaskState::InputRequired, 30_000).await;
    assert!(!is_here("new").await);
    create("fourth", TaskState::InputRequired, 30_000).await;
    assert!(!is_here("asks").await);

    // Somebody answers, so the task works again and does not count.
    let again = long("login", TaskState::Working, 30_000);
    store.update(again).await.unwrap();
    create("fifth", TaskState::InputRequired, 30_000).await;
    for id in ["works", "login", "third", "fourth", "fifth"] {
        assert!(is_here(id).await, "{id}");
    }

    // Its caller can read one that is too large, until the next one comes.
    let large = long("login", TaskState::Completed, 200_000);
    store.update(large).await.unwrap();
    assert!(is_here("login").await && !is_here("fifth").await);
    create("next", TaskState::Completed, 10).await;
    assert!(!is_here("login").await);
    assert!(is_here("next").await && is_here("works").await);
}
