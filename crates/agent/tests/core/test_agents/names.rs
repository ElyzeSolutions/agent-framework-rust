//! The name of an agent: as the name of a tool, and for the client.

use agent_framework_agent::ChatAgent;
use agent_framework_core::{AgentExt, AgentInfo};
use agent_framework_testkit::{FakeClient, in_time};

fn tool_name(agent: &str) -> String {
    let agent = ChatAgent::builder(FakeClient::default()).name(agent);
    let tool = agent.build().unwrap().as_tool().build().unwrap();
    tool.name().to_owned()
}

#[test]
fn test_sanitize_agent_name_none() {
    let agent = ChatAgent::builder(FakeClient::default()).build().unwrap();
    assert!(agent.as_tool().build().is_err());
}

#[test]
fn test_sanitize_agent_name_valid() {
    assert_eq!(tool_name("valid_name"), "valid_name");
    assert_eq!(tool_name("ValidName123"), "ValidName123");
}

#[test]
fn test_sanitize_agent_name_replaces_invalid_chars() {
    assert_eq!(tool_name("Agent Name!"), "Agent_Name");
}

/// The client reads who runs in each request. Nobody has to change the client for it, so many agents can share one.
#[tokio::test]
async fn test_chat_agent_calls_update_agent_name_on_client() {
    let client = FakeClient::default();
    let agent = ChatAgent::builder(client.clone()).name("TestAgent");
    let agent = agent.description("Test description").build().unwrap();
    in_time(agent.run("Hello")).await.unwrap();
    let request = client.requests().remove(0);
    let info = request.call.values.get::<AgentInfo>().unwrap();
    assert_eq!(info.name.as_deref(), Some("TestAgent"));
    assert_eq!(info.description.as_deref(), Some("Test description"));
}
