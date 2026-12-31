//! Another client for one run.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_agent::{ChatAgent, RunClient};
use agent_framework_core::types::ErrorKind;
use agent_framework_core::{AgentExt as _, ChatClient};
use agent_framework_testkit::{FakeClient, say};

use crate::support::{broken, play};

/// An agent, its client, the client of a run, and how often the function ran.
struct Setup {
    agent: ChatAgent,
    original: FakeClient,
    other: FakeClient,
    count: Arc<AtomicUsize>,
}

impl Setup {
    fn new() -> Self {
        let original = FakeClient::new([say("Original response")]);
        Self {
            agent: ChatAgent::builder(original.clone()).build().unwrap(),
            original,
            other: FakeClient::new([say("Transformed response"), say("Transformed response")]),
            count: Arc::default(),
        }
    }

    fn value(&self) -> RunClient {
        let (other, count) = (self.other.clone(), Arc::clone(&self.count));
        RunClient::new(move |_| {
            count.fetch_add(1, Ordering::SeqCst);
            Ok(Arc::new(other.clone()))
        })
    }

    /// How often: the function, the client of the agent, the other one.
    fn counts(&self) -> (usize, usize, usize) {
        let made = self.count.load(Ordering::SeqCst);
        (made, self.original.calls(), self.other.calls())
    }
}

async fn uses_the_other_client(is_streamed: bool) {
    let setup = Setup::new();
    let run = setup.agent.run("Test message").value(setup.value());
    let answer = play(run, is_streamed).await.unwrap();
    assert_eq!(answer.text(), "Transformed response");
    assert_eq!(setup.counts(), (1, 0, 1));
}

#[tokio::test]
async fn run_async_with_chat_client_factory_uses_transformed_client_async() {
    uses_the_other_client(false).await;
    // The function gets the client of the agent.
    let setup = Setup::new();
    let own = Arc::clone(setup.agent.client());
    let same = RunClient::new(move |client: &Arc<dyn ChatClient>| {
        assert!(Arc::ptr_eq(client, &own));
        Ok(Arc::clone(client))
    });
    let answer = play(setup.agent.run("Hi").value(same), false).await;
    assert_eq!(answer.unwrap().text(), "Original response");
}

#[tokio::test]
async fn run_streaming_async_with_chat_client_factory_uses_transformed_client_async() {
    uses_the_other_client(true).await;
}

#[tokio::test]
async fn run_async_multiple_calls_chat_client_factory_called_each_time_async() {
    let setup = Setup::new();
    let value = setup.value();
    for _ in 0..2 {
        let run = setup.agent.run("Test message").value(value.clone());
        play(run, false).await.unwrap();
    }
    assert_eq!(setup.counts(), (2, 0, 2));
}

#[tokio::test]
async fn run_async_after_factory_call_without_factory_uses_original_client_async() {
    let setup = Setup::new();
    let run = setup.agent.run("Test message").value(setup.value());
    play(run, false).await.unwrap();
    let answer = play(setup.agent.run("Test message"), false).await;
    assert_eq!(answer.unwrap().text(), "Original response");
    assert_eq!(setup.counts(), (1, 1, 1));
}

/// A function in Rust cannot give nothing. It gives an error, and the run ends with it.
#[tokio::test]
async fn run_async_chat_client_factory_returns_null_throws_exception_async() {
    let setup = Setup::new();
    let run = setup.agent.run("Test message");
    let run = run.value(RunClient::new(|_| Err(broken())));
    let error = play(run, false).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClient);
    assert_eq!(setup.counts(), (0, 0, 0));
}
