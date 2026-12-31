use agent_framework_agent::ChatAgent;
use agent_framework_core::{AgentExt as _, ChatOptions, ResponseFormat};
use agent_framework_testkit::FakeClient;
use serde_json::json;

use crate::support::{last, play};

fn format(name: &str) -> ResponseFormat {
    ResponseFormat::schema(name, json!({"type": "object", "properties": {}}))
}

fn with(format: Option<ResponseFormat>) -> ChatOptions {
    ChatOptions {
        response_format: format,
        ..ChatOptions::default()
    }
}

/// The format that the client gets.
async fn seen(agent: Option<ResponseFormat>, run: Option<ResponseFormat>) -> ResponseFormat {
    let client = FakeClient::default();
    let agent = ChatAgent::builder(client.clone()).options(&with(agent));
    let agent = agent.build().unwrap();
    play(agent.run("Hi").options(with(run)), false)
        .await
        .unwrap();
    last(&client).options.response_format.unwrap()
}

#[tokio::test]
async fn run_async_response_format_provided_at_agent_initialization_is_propagated_to_chat_client_async()
 {
    assert_eq!(seen(Some(format("agent")), None).await, format("agent"));
}

#[tokio::test]
async fn run_async_response_format_provided_at_agent_invocation_is_propagated_to_chat_client_async()
{
    assert_eq!(seen(None, Some(format("run"))).await, format("run"));
}

#[tokio::test]
async fn run_async_response_format_provided_at_agent_invocation_overrides_one_provided_at_agent_initialization_async()
 {
    let seen = seen(Some(format("agent")), Some(format("run"))).await;
    assert_eq!(seen, format("run"));
}
