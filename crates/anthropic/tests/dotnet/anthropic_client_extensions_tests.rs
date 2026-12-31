//! `Extensions/AnthropicClientExtensionsTests.cs`

use agent_framework_agent::ChatAgent;
use agent_framework_core::{AgentExt as _, ChatOptions};

use crate::requests::{Service, client_of};

/// The options of the agent win over the 1024 tokens that the client asks for by itself.
#[tokio::test]
async fn create_ai_agent_with_explicit_max_tokens_uses_provided_value_async() {
    let service = Service::new();
    let options = ChatOptions {
        max_tokens: Some(8192),
        ..ChatOptions::default()
    };
    let agent = ChatAgent::builder(client_of(&service))
        .options(&options)
        .build();
    let agent = agent.unwrap();
    agent.run("Test message").await.unwrap();
    assert_eq!(service.bodies()[0]["max_tokens"], 8192);
}
