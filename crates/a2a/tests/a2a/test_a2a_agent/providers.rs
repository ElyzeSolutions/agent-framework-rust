//! Context providers of an agent on another machine.

use std::sync::{Arc, Mutex};

use agent_framework_a2a::A2AAgent;
use agent_framework_core::types::Result;
use agent_framework_core::{
    AgentExt as _, BoxFuture, ContextProvider, FinishedTurn, Session, Turn,
};

use crate::remote::*;

/// The input before the runs, and the answers after them.
#[derive(Clone, Default)]
struct Tracking {
    before: Arc<Mutex<Vec<String>>>,
    after: Arc<Mutex<Vec<String>>>,
}

impl Tracking {
    fn inputs(&self) -> Vec<String> {
        self.before.lock().unwrap().clone()
    }

    fn answers(&self) -> Vec<String> {
        self.after.lock().unwrap().clone()
    }
}

impl ContextProvider for Tracking {
    fn id(&self) -> &'static str {
        "tracking-provider"
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        let input = turn.input.last().unwrap().text();
        self.before.lock().unwrap().push(input);
        Box::pin(async { Ok(()) })
    }

    fn after_run<'a>(&'a self, turn: &'a FinishedTurn) -> BoxFuture<'a, Result<()>> {
        self.after.lock().unwrap().push(turn.answer.text());
        Box::pin(async { Ok(()) })
    }
}

/// An agent that answers "Hello from A2A" once.
async fn tracked() -> (A2AAgent, Tracking) {
    let (remote, tracking) = (Remote::default(), Tracking::default());
    remote.add(says("msg-1", "Hello from A2A"));
    let agent = remote.builder().context_provider(tracking.clone());
    (agent.build().await.unwrap(), tracking)
}

#[tokio::test]
async fn test_run_invokes_context_providers() {
    let (agent, tracking) = tracked().await;
    let answer = agent.run("Hello").session(&Session::new()).await.unwrap();
    assert_eq!(tracking.inputs().len(), 1);
    assert_eq!(tracking.answers().len(), 1);
    assert_eq!(answer.text(), "Hello from A2A");
}

#[tokio::test]
async fn test_run_streaming_invokes_context_providers() {
    let (agent, tracking) = tracked().await;
    let (updates, _) = streamed(&agent, within(&Session::new(), "Hello")).await;
    assert_eq!(tracking.inputs().len(), 1);
    assert_eq!(tracking.answers().len(), 1);
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].text(), "Hello from A2A");
}

#[tokio::test]
async fn test_context_providers_receive_response() {
    let (agent, tracking) = tracked().await;
    agent.run("Hello").session(&Session::new()).await.unwrap();
    assert_eq!(tracking.answers(), ["Hello from A2A"]);
}

#[tokio::test]
async fn test_context_providers_receive_input_messages() {
    let (agent, tracking) = tracked().await;
    agent
        .run("Hello world")
        .session(&Session::new())
        .await
        .unwrap();
    assert_eq!(tracking.inputs(), ["Hello world"]);
}

#[tokio::test]
async fn test_run_without_context_providers() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(says("msg-1", "Hello"));
    assert_eq!(agent.run("Hello").await.unwrap().text(), "Hello");
}

#[tokio::test]
async fn test_run_creates_session_for_providers_when_none_provided() {
    let (agent, tracking) = tracked().await;
    agent.run("Hello").await.unwrap();
    assert_eq!(tracking.inputs().len(), 1);
    assert_eq!(tracking.answers().len(), 1);
}
