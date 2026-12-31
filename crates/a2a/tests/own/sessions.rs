//! Conversations that the server keeps.

use std::sync::Arc;

use agent_framework_a2a::{A2AExecutor, A2AServer, Answers};
use agent_framework_agent::{MemorySessionStore, SessionKey, SessionStore};
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{BoxFuture, Session};
use serde_json::{Value, json};

use crate::fake_agent::{Act, FakeAgent};
use crate::site::{Site, text, with};

fn key() -> SessionKey {
    SessionKey::new("ctx")
        .unwrap()
        .with("agent", "Test Agent")
        .unwrap()
}

async fn site(agent: &FakeAgent, store: Arc<dyn SessionStore>, answers: Answers) -> Site {
    let executor = A2AExecutor::builder(agent.clone()).sessions(store);
    let server = A2AServer::builder(executor.build().unwrap()).answers(answers);
    Site::of(&server.build()).await
}

fn hello() -> Value {
    with(text("Hello"), "/message/contextId", json!("ctx"))
}

async fn runs(store: &MemorySessionStore) -> Option<u64> {
    let session = store.load(&key()).await.unwrap()?;
    session.get("runs").unwrap()
}

#[tokio::test]
async fn the_next_message_goes_on_with_the_session() {
    for answers in [Answers::Tasks, Answers::Messages] {
        let store = Arc::new(MemorySessionStore::new());
        let agent = FakeAgent::saying("Hi");
        let site = site(&agent, Arc::clone(&store) as _, answers).await;
        for _ in 0..3 {
            site.result("", "SendMessage", &hello()).await;
        }
        assert_eq!(runs(&store).await, Some(3));
    }
}

/// Else the last one to save would delete what the other one wrote.
#[tokio::test(flavor = "multi_thread")]
async fn messages_at_the_same_time_wait_for_each_other() {
    let store = Arc::new(MemorySessionStore::new());
    let agent = FakeAgent::saying("Hi");
    let site = site(&agent, Arc::clone(&store) as _, Answers::Messages).await;
    let hello = hello();
    let calls = (0..20).map(|_| site.result("", "SendMessage", &hello));
    futures_util::future::join_all(calls).await;
    assert_eq!(runs(&store).await, Some(20));
}

/// Tools can have run before the failure, so the session is worth to keep.
#[tokio::test]
async fn a_run_that_failed_or_stopped_keeps_its_session() {
    let store = Arc::new(MemorySessionStore::new());
    let agent = FakeAgent::failing(Error::new(ErrorKind::Agent, "no")).then(Act::Wait);
    let site = site(&agent, Arc::clone(&store) as _, Answers::Tasks).await;
    site.result("", "SendMessage", &hello()).await;
    assert_eq!(runs(&store).await, Some(1));
    let now = with(
        hello(),
        "/configuration",
        json!({"returnImmediately": true}),
    );
    let task = site.result("", "SendMessage", &now).await["task"].take();
    agent.until_waiting(1).await;
    site.result("", "CancelTask", &json!({"id": task["id"]}))
        .await;
    let work = async {
        while runs(&store).await != Some(2) {
            tokio::task::yield_now().await;
        }
    };
    crate::remote::in_time(work).await;
}

/// A store that is full.
struct Full;

impl SessionStore for Full {
    fn load<'a>(&'a self, _: &'a SessionKey) -> BoxFuture<'a, Result<Option<Session>>> {
        Box::pin(async { Ok(None) })
    }

    fn save<'a>(&'a self, _: &'a SessionKey, _: &'a Session) -> BoxFuture<'a, Result<()>> {
        Box::pin(async { Err(Error::new(ErrorKind::Agent, "disk /secret is full")) })
    }

    fn delete<'a>(&'a self, _: &'a SessionKey) -> BoxFuture<'a, Result<()>> {
        Box::pin(async { Ok(()) })
    }
}

/// Else the next message would go on without this one, and nobody would know.
#[tokio::test]
async fn a_session_that_is_not_saved_fails_the_run() {
    let agent = FakeAgent::saying("Hi");
    let tasks = site(&agent, Arc::new(Full), Answers::Tasks).await;
    let task = tasks.result("", "SendMessage", &hello()).await["task"].take();
    assert_eq!(task["status"]["state"], "TASK_STATE_FAILED");
    assert!(!task.to_string().contains("secret"));
    let messages = site(&agent, Arc::new(Full), Answers::Messages).await;
    let (_, text) = messages.error("", "SendMessage", &hello()).await;
    assert!(!text.contains("secret"));
}
