use agent_framework_agent::ChatAgent;
use agent_framework_core::types::Message;
use agent_framework_core::{Agent as _, AgentExt as _};
use agent_framework_testkit::{FakeClient, say};

use crate::support::{play, sent};

async fn run_without_input(is_streamed: bool) {
    let client = FakeClient::new([say("Hi")]);
    let agent = ChatAgent::builder(client.clone()).build().unwrap();
    let run = agent.run(Vec::<Message>::new());
    assert_eq!(play(run, is_streamed).await.unwrap().text(), "Hi");
    assert_eq!(sent(&client), [""; 0]);
}

#[tokio::test]
async fn invoke_without_message_calls_mocked_invoke_with_empty_array_async() {
    run_without_input(false).await;
}

#[tokio::test]
async fn invoke_streaming_without_message_calls_mocked_invoke_with_empty_array_async() {
    run_without_input(true).await;
}

#[tokio::test]
async fn validate_agent_id_is_idempotent() {
    let build = || ChatAgent::builder(FakeClient::default()).build().unwrap();
    let agent = build();
    let id = agent.info().id.to_string();
    assert_ne!(id, "");
    agent.run("Hi").await.unwrap();
    assert_eq!(*agent.info().id, *id);
    assert_ne!(*build().info().id, *id);
}
