use std::sync::Arc;

use agent_framework_core::types::Error;
use agent_framework_declarative::{AgentFactory, ConnectionDefinition, ConnectionKind};
use agent_framework_testkit::FakeClient;

use crate::support::text;

fn with_openai() -> AgentFactory {
    let make = |_: &_| Ok(Arc::new(FakeClient::default()) as _);
    AgentFactory::new()
        .provider("OpenAI", make)
        .provider("OpenAI.Chat", make)
}

fn reference_error(factory: &AgentFactory, name: &str) -> Error {
    let yaml = format!(
        "
kind: Prompt
name: TestAgent
instructions: Test agent
model:
  id: gpt-4
  provider: OpenAI
  apiType: Chat
  connection:
    kind: reference
    name: {name}
"
    );
    factory.agent_from_yaml(&yaml).unwrap_err()
}

#[test]
fn test_reference_connection_requires_connections_dict() {
    let error = reference_error(&with_openai(), "my-connection");
    let expected = "Connections must be provided to resolve ReferenceConnection";
    assert_eq!(error.message(), expected);
}

#[test]
fn test_reference_connection_not_found_raises() {
    let other = ConnectionDefinition {
        kind: ConnectionKind::Anonymous {
            endpoint: text("https://api.example.com"),
        },
        ..ConnectionDefinition::default()
    };
    let factory = with_openai().connection("other-connection", other);
    let error = reference_error(&factory, "missing-connection");
    let expected =
        "ReferenceConnection with name missing-connection not found in provided connections.";
    assert_eq!(error.message(), expected);
}

const WITHOUT_ID: &str = "
kind: Prompt
name: TestAgent
instructions: Test agent
model:
  provider: OpenAI
";

#[test]
fn test_model_without_id_uses_provided_client() {
    let client: Arc<dyn agent_framework_core::ChatClient> = Arc::new(FakeClient::default());
    let factory = with_openai().shared_client(Arc::clone(&client));
    let agent = factory.agent_from_yaml(WITHOUT_ID).unwrap();
    assert!(Arc::ptr_eq(agent.client(), &client));
}

#[test]
fn test_model_without_id_and_no_client_raises() {
    let error = with_openai().agent_from_yaml(WITHOUT_ID).unwrap_err();
    assert!(
        error.message().starts_with("ChatClient must be provided"),
        "{error}"
    );
}
