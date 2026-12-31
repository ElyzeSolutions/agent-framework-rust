//! Runs that end early.

use agent_framework_a2a::protocol::TaskState;
use agent_framework_a2a::server::{
    AgentExecutor as _, ExecutorContext, InMemoryTaskStore, TaskStore,
};
use agent_framework_a2a::{A2AExecutor, A2AServer, Answers};
use futures_util::StreamExt as _;
use serde_json::json;

use crate::fake_agent::{Act, FakeAgent};
use crate::remote::task;
use crate::site::{Site, by_header, text, with};

fn server(agent: &FakeAgent, answers: Answers) -> A2AServer {
    let executor = A2AExecutor::builder(agent.clone()).build().unwrap();
    A2AServer::builder(executor).answers(answers).build()
}

#[tokio::test]
async fn a_canceled_task_stops_the_agent() {
    let agent = FakeAgent::new(Act::Wait);
    let site = Site::of(&server(&agent, Answers::Tasks)).await;
    let params = with(
        text("Work"),
        "/configuration",
        json!({"returnImmediately": true}),
    );
    let task = site.result("", "SendMessage", &params).await["task"].take();
    agent.until_waiting(1).await;
    let canceled = site
        .result("", "CancelTask", &json!({"id": task["id"]}))
        .await;
    assert_eq!(canceled["status"]["state"], "TASK_STATE_CANCELED");
    agent.until_waiting(0).await;
}

/// Without an end, a caller would wait for ever.
#[tokio::test]
async fn an_agent_that_panics_fails_its_task_only() {
    let agent = FakeAgent::new(Act::Panic);
    let site = Site::of(&server(&agent, Answers::Tasks)).await;
    let task = site.result("", "SendMessage", &text("Work")).await["task"].take();
    assert_eq!(task["status"]["state"], "TASK_STATE_FAILED");
    let site = Site::of(&server(&agent, Answers::Messages)).await;
    let (_, text) = site.error("", "SendMessage", &text("Work")).await;
    assert!(!text.contains("panics"), "{text}");
}

/// The answer would go nowhere.
#[tokio::test]
async fn a_caller_that_goes_away_stops_a_run_without_a_task() {
    let agent = FakeAgent::new(Act::Wait);
    let server = server(&agent, Answers::Messages);
    let site = Site::of(&server).await;
    let params = text("Work");
    let call = site.call("", "SendMessage", &params);
    tokio::select! {
        answered = call => panic!("an answer: {answered:?}"),
        () = agent.until_waiting(1) => {}
    }
    agent.until_waiting(0).await;
}

fn context(task_id: &str) -> ExecutorContext {
    use agent_framework_a2a::protocol::{Message, Part, Role};
    ExecutorContext {
        message: Some(Message::new(Role::User, vec![Part::text("Work")])),
        task_id: task_id.to_owned(),
        stored_task: None,
        context_id: "ctx".to_owned(),
        metadata: None,
        user: None,
        service_params: std::collections::HashMap::new(),
        tenant: None,
    }
}

#[tokio::test]
async fn events_that_nobody_reads_stop_the_agent() {
    let agent = FakeAgent::new(Act::Wait);
    let executor = A2AExecutor::builder(agent.clone()).build().unwrap();
    let mut events = executor.execute(context("t"));
    events.next().await.unwrap().unwrap();
    agent.until_waiting(1).await;
    drop(events);
    agent.until_waiting(0).await;
}

/// Another server can start two runs for one task. A cancel stops both, and no other task.
#[tokio::test]
async fn a_cancel_stops_all_runs_of_its_task() {
    let agent = FakeAgent::new(Act::Wait);
    let executor = A2AExecutor::builder(agent.clone()).build().unwrap();
    let ids = ["one", "one", "two"];
    let runs = ids.map(|id| executor.execute(context(id)));
    agent.until_waiting(3).await;
    executor
        .cancel(context("one"))
        .next()
        .await
        .unwrap()
        .unwrap();
    agent.until_waiting(1).await;
    drop(runs);
    agent.until_waiting(0).await;
}

/// The stores of the program can have the same id for two callers.
#[tokio::test]
async fn a_cancel_does_not_stop_the_run_of_another_caller() {
    let agent = FakeAgent::new(Act::Wait);
    let executor = A2AExecutor::builder(agent.clone()).build().unwrap();
    let mut stores = std::collections::HashMap::new();
    for caller in ["ana", "ben"] {
        let store = InMemoryTaskStore::new();
        let task = task("same", "ctx", TaskState::InputRequired);
        store.create(task).await.unwrap();
        stores.insert(caller, std::sync::Arc::new(store));
    }
    let server = A2AServer::builder(executor)
        .isolate_by(by_header)
        .task_store_for(move |caller| {
            let store = std::sync::Arc::clone(&stores[caller.unwrap()]);
            store as std::sync::Arc<dyn TaskStore>
        });
    let site = Site::of(&server.build()).await;
    let params = with(text("Work"), "/message/taskId", json!("same"));
    let params = with(params, "/configuration", json!({"returnImmediately": true}));
    site.result("ana", "SendMessage", &params).await;
    agent.until_waiting(1).await;
    let id = json!({"id": "same"});
    let canceled = site.result("ben", "CancelTask", &id).await;
    assert_eq!(canceled["status"]["state"], "TASK_STATE_CANCELED");
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    agent.until_waiting(1).await;
    site.result("ana", "CancelTask", &id).await;
    agent.until_waiting(0).await;
}
