//! Several callers at one server.

use std::sync::Arc;

use agent_framework_a2a::server::{InMemoryTaskStore, TaskStore};
use agent_framework_a2a::{A2AExecutor, A2ARequest, A2AServer, Answers};
use agent_framework_agent::MemorySessionStore;
use serde_json::{Value, json};

use crate::fake_agent::{Act, FakeAgent};
use crate::site::{Site, by_header, text, with};

pub struct Place {
    agent: FakeAgent,
    pub site: Site,
    store: Arc<InMemoryTaskStore>,
}

pub async fn place(act: Act, answers: Answers) -> Place {
    let agent = FakeAgent::new(act);
    let sessions = Arc::new(MemorySessionStore::new());
    let executor = A2AExecutor::builder(agent.clone()).sessions(sessions);
    let store = Arc::new(InMemoryTaskStore::new());
    let server = A2AServer::builder(executor.build().unwrap())
        .answers(answers)
        .task_store(Arc::clone(&store) as Arc<dyn TaskStore>)
        .isolate_by(by_header)
        .build();
    let site = Site::of(&server).await;
    Place { agent, site, store }
}

pub fn saying() -> Act {
    use agent_framework_core::types::{AgentResponse, Content};
    let message = crate::fake_agent::assistant(vec![Content::text("Hi")]);
    Act::Say(Box::new(AgentResponse::new(vec![message])))
}

fn in_context(id: &str) -> Value {
    with(text("Hello"), "/message/contextId", json!(id))
}

#[tokio::test]
async fn nobody_sees_or_changes_the_task_of_another_one() {
    let place = place(Act::Wait, Answers::Tasks).await;
    let params = with(
        in_context("ctx"),
        "/configuration",
        json!({"returnImmediately": true}),
    );
    let task = place.site.result("alice", "SendMessage", &params).await["task"].take();
    let id = json!({"id": task["id"]});
    for method in ["GetTask", "CancelTask", "SubscribeToTask"] {
        let (code, text) = place.site.error("bob", method, &id).await;
        let not_found = agent_framework_a2a::protocol::error_code::TASK_NOT_FOUND;
        assert_eq!(code, i64::from(not_found), "{method}: {text}");
        assert!(!text.contains("::"), "{text}");
    }
    let next = with(text("More"), "/message/taskId", task["id"].clone());
    place.site.error("bob", "SendMessage", &next).await;
    let list = place.site.result("bob", "ListTasks", &json!({})).await;
    assert_eq!(list["tasks"].as_array().unwrap().len(), 0);
    assert_eq!(list["totalSize"].as_i64().unwrap_or_default(), 0);
    let list = place.site.result("alice", "ListTasks", &json!({})).await;
    assert_eq!(list["tasks"][0]["id"], task["id"]);
    assert_eq!(list["tasks"][0]["contextId"], "ctx");
    // Bob did not stop the run of Alice.
    place.agent.until_waiting(1).await;
    place.site.result("alice", "CancelTask", &id).await;
    place.agent.until_waiting(0).await;
}

#[tokio::test]
async fn one_id_is_two_conversations_for_two_callers() {
    let place = place(saying(), Answers::Messages).await;
    for caller in ["alice", "bob", "alice"] {
        let result = place
            .site
            .result(caller, "SendMessage", &in_context("ctx"))
            .await;
        assert_eq!(result["message"]["contextId"], "ctx");
    }
    let requests = place.agent.requests();
    let known = |at: usize| {
        let values = &requests[at].values;
        values.get::<A2ARequest>().unwrap().caller.clone()
    };
    assert_eq!(known(0).as_deref(), Some("alice"));
    assert_eq!(known(1).as_deref(), Some("bob"));
    let id = |at: usize| requests[at].session.as_ref().unwrap().id().to_owned();
    assert_eq!(id(0), id(2));
    assert_ne!(id(0), id(1));
}

/// Without a store of its own, a history outside of the agent finds its messages with the id of the session.
#[tokio::test]
async fn sessions_without_a_store_belong_to_a_caller_too() {
    let agent = FakeAgent::saying("Hi");
    let executor = A2AExecutor::builder(agent.clone()).build().unwrap();
    let server = A2AServer::builder(executor).isolate_by(by_header).build();
    let site = Site::of(&server).await;
    // Both names make the same text when somebody only puts them together.
    for (caller, id) in [("a", "b::c"), ("a::b", "c")] {
        site.result(caller, "SendMessage", &in_context(id)).await;
    }
    let ids: Vec<_> = agent
        .requests()
        .iter()
        .map(|one| one.session.clone().unwrap())
        .collect();
    assert_ne!(ids[0].id(), ids[1].id());
}

#[tokio::test]
async fn a_caller_without_a_name_gets_nothing() {
    let place = place(saying(), Answers::Tasks).await;
    for method in [
        "SendMessage",
        "SendStreamingMessage",
        "GetTask",
        "ListTasks",
    ] {
        let params = with(text("Hello"), "/id", json!("t"));
        let (_, text) = place.site.error(" ", method, &params).await;
        assert_eq!(
            text,
            "Agent isolation key is required but was not provided."
        );
    }
    assert_eq!(place.agent.requests().len(), 0);
}

/// The store has the name of the caller in front of each id. No answer shows it.
#[tokio::test]
async fn the_store_knows_the_caller_and_the_answers_do_not() {
    let place = place(saying(), Answers::Tasks).await;
    let task = place
        .site
        .result("al:ice", "SendMessage", &in_context("ctx"))
        .await["task"]
        .take();
    let id = task["id"].as_str().unwrap();
    assert!(!task.to_string().contains("al:ice"));
    let stored = place.store.get(&format!("al\\:ice::{id}")).await.unwrap();
    assert_eq!(stored.unwrap().context_id, "al\\:ice::ctx");
}
