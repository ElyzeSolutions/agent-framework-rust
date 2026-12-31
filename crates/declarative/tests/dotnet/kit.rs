//! The definitions of agents in the .NET tests, and what reads them.

use std::sync::Arc;

use agent_framework_agent::ChatAgent;
use agent_framework_core::{Tool, ToolRunner};
use agent_framework_declarative::{
    AgentDefinition, AgentFactory, AllowedValues, ToolDefinition, from_yaml,
};
use agent_framework_testkit::FakeClient;
use serde_json::Value as Json;

pub const EVERYTHING: &str = include_str!("../samples/dotnet/everything.yaml");
pub const OUTPUT_SCHEMA: &str = include_str!("../samples/dotnet/output_schema.yaml");
pub const API_KEY: &str = include_str!("../samples/dotnet/api_key.yaml");
pub const REMOTE: &str = include_str!("../samples/dotnet/remote.yaml");
pub const VARIABLES: &str = include_str!("../samples/dotnet/variables.yaml");
pub const OPENAI_CHAT: &str = include_str!("../samples/dotnet/openai_chat.yaml");
pub const CURRENT_MODELS: &str = include_str!("../samples/dotnet/current_models.yaml");
pub const SNAKE_CASE: &str = include_str!("../samples/dotnet/snake_case.yaml");
pub const TEST_AGENT: &str = include_str!("../samples/dotnet/test_agent.yaml");

pub fn read(yaml: &str) -> AgentDefinition {
    read_with(yaml, &AllowedValues::none())
}

pub fn read_with(yaml: &str, allowed: &AllowedValues) -> AgentDefinition {
    AgentDefinition::from_value(&from_yaml(yaml).unwrap(), allowed).unwrap()
}

/// A factory with one client for definitions without a provider, and one for the chat interface of `OpenAI`.
pub fn factory() -> AgentFactory {
    let factory = AgentFactory::new().client(FakeClient::default());
    factory.provider("OpenAI.Chat", |request| {
        assert!(request.endpoint().is_some() && request.key().is_some());
        Ok(Arc::new(FakeClient::default()))
    })
}

pub fn make(yaml: &str) -> ChatAgent {
    factory().agent_from_yaml(yaml).unwrap()
}

/// The one tool of this kind.
pub fn tool_of(yaml: &str, kind: &str) -> ToolDefinition {
    let mut tools = read(yaml).tools;
    tools.retain(|tool| tool.kind.name() == kind);
    assert_eq!(tools.len(), 1, "{kind}");
    tools.remove(0)
}

/// What the service of the model gets for a tool.
pub fn service(tool: &ToolDefinition) -> Json {
    sent(&factory().tool_of(tool).unwrap())
}

pub fn sent(tool: &Tool) -> Json {
    match tool.runner() {
        ToolRunner::Service(json) => Json::Object((**json).clone()),
        _ => panic!("{tool:?} is no tool of the service"),
    }
}
