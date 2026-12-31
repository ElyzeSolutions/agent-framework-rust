//! An executor and a store of the program behind the ready server.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use agent_framework_a2a::protocol::*;
use agent_framework_a2a::server::{AgentExecutor, ExecutorContext, InMemoryTaskStore, TaskStore};
use agent_framework_a2a::{A2AServer, Answers, TaskPlace};
use futures_util::StreamExt as _;
use futures_util::stream::{self, BoxStream};
use serde_json::json;

use crate::site::{Site, by_header, text, with};

type Events = BoxStream<'static, Result<StreamResponse, A2AError>>;

/// Completes each task at once.
struct Quick;

impl AgentExecutor for Quick {
    fn execute(&self, context: ExecutorContext) -> Events {
        let place = TaskPlace {
            task_id: context.task_id,
            context_id: context.context_id,
        };
        stream::iter([Ok(place.status(TaskState::Completed, None))]).boxed()
    }

    fn cancel(&self, _: ExecutorContext) -> Events {
        stream::empty().boxed()
    }
}

#[tokio::test]
async fn an_executor_of_the_program_has_a_store_for_each_caller() {
    let stores: Arc<Mutex<HashMap<String, Arc<InMemoryTaskStore>>>> = Arc::default();
    let of_caller = {
        let stores = Arc::clone(&stores);
        move |caller: Option<&str>| {
            let mut stores = stores.lock().unwrap();
            let store = stores.entry(caller.unwrap().to_owned()).or_default();
            Arc::clone(store) as Arc<dyn TaskStore>
        }
    };
    // An own executor always answers with tasks.
    let server = A2AServer::with_executor(Quick)
        .answers(Answers::Messages)
        .isolate_by(by_header)
        .task_store_for(of_caller);
    let site = Site::of(&server.build()).await;
    let result = site.result("one", "SendMessage", &text("Hello")).await;
    let task = &result["task"];
    assert_eq!(task["status"]["state"], "TASK_STATE_COMPLETED");
    let id = json!({"id": task["id"]});
    // The store knows the id as the caller does.
    let store = Arc::clone(&stores.lock().unwrap()["one"]);
    let stored = store.get(task["id"].as_str().unwrap()).await.unwrap();
    assert_eq!(stored.unwrap().status.state, TaskState::Completed);
    let other = site.call("two", "GetTask", &id).await;
    assert!(other.text.contains("-32001"), "{}", other.text);
}

/// The server cannot send notifications. A caller that wants them gets an error, and no task that nobody works on.
#[tokio::test]
async fn a_wish_for_notifications_leaves_no_task() {
    let site = Site::of(&A2AServer::with_executor(Quick).build()).await;
    let config = json!({"taskPushNotificationConfig": {"url": "https://example.com"}});
    let params = with(text("Hello"), "/configuration", config);
    for method in ["SendMessage", "SendStreamingMessage"] {
        let refused = site.call("", method, &params).await;
        assert!(refused.text.contains("-32003"), "{}", refused.text);
    }
    let tasks = site.result("", "ListTasks", &json!({})).await;
    assert!(
        tasks["tasks"].as_array().is_none_or(Vec::is_empty),
        "{tasks}"
    );
}
