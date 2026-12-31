//! `AIProjectClientExtensionsTests.cs`: agents that are made from a project.

use agent_framework_agent::ChatAgent;
use agent_framework_core::AgentExt as _;
use agent_framework_foundry::FoundryChatClient;

use crate::foundry::own;
use crate::requests::{Service, run};

fn agent(service: &Service) -> ChatAgent {
    let client = FoundryChatClient::builder().model("gpt-4o-mini");
    let client = client.project(own(service).build().unwrap());
    let agent = ChatAgent::builder(client.build().unwrap()).instructions("Be brief.");
    agent.build().unwrap()
}

#[test]
fn as_ai_agent_rapi_with_model_and_instructions_stamps_agent_framework_user_agent_segment_async() {
    let service = Service::new();
    run(async { agent(&service).run("Hello").await }).unwrap();
    let request = service.request();
    let user_agent = request.headers["user-agent"].to_str().unwrap();
    let own = format!("agent-framework-rust/{}", env!("CARGO_PKG_VERSION"));
    assert!(user_agent.starts_with(&own), "{user_agent}");
}

#[test]
fn as_ai_agent_rapi_with_model_and_instructions_exposes_foundry_chat_client_and_provider_name() {
    let agent = agent(&Service::new());
    let info = agent.client().info();
    assert_eq!(info.provider, "azure.ai.foundry");
    assert_eq!(info.model.as_deref(), Some("gpt-4o-mini"));
}
