use agent_framework_core::{Agent as _, Environment, Secret};
use agent_framework_declarative::{
    AgentDefinition, AgentFactory, AllowedValues, ConnectionKind, from_yaml,
};
use agent_framework_testkit::FakeClient;

const DESCRIPTION: &str = "
kind: Prompt
name: test-agent
description: =Env.TEST_DESCRIPTION
instructions: Hello world
";

const API_KEY: &str = "
kind: Prompt
name: test-agent
description: Test agent
instructions: Hello
model:
  id: gpt-4
  provider: OpenAI
  apiType: Chat
  connection:
    kind: key
    apiKey: =Env.MY_API_KEY
";

/// The environment of a process, where the program allows only the variables with these names.
fn allowed(names: &[&str]) -> AllowedValues {
    let environment = Environment::empty()
        .with("TEST_DESCRIPTION", "Description from env")
        .with("MY_API_KEY", "secret-key-123");
    AllowedValues::none().allow(&environment, names.iter().copied())
}

#[test]
fn test_agent_factory_safe_mode_default_is_true() {
    assert_eq!(AgentFactory::new().allowed_names().count(), 0);
}

#[test]
fn test_agent_factory_safe_mode_can_be_set_false() {
    let factory = AgentFactory::new().allowed_values(allowed(&["MY_API_KEY"]));
    assert_eq!(factory.allowed_names().collect::<Vec<_>>(), ["MY_API_KEY"]);
    assert!(!format!("{factory:?}").contains("secret-key-123"));
}

#[test]
fn test_agent_factory_safe_mode_blocks_env_in_yaml() {
    // One allowed variable does not open the others.
    for allowed in [AllowedValues::none(), allowed(&["MY_API_KEY"])] {
        let factory = AgentFactory::new().client(FakeClient::default());
        let agent = factory.allowed_values(allowed).agent_from_yaml(DESCRIPTION);
        let description = agent.unwrap().info().description.clone();
        assert_eq!(description.as_deref(), Some("=Env.TEST_DESCRIPTION"));
    }
}

#[test]
fn test_agent_factory_safe_mode_false_allows_env_in_yaml() {
    let factory = AgentFactory::new().client(FakeClient::default());
    let factory = factory.allowed_values(allowed(&["TEST_DESCRIPTION"]));
    let agent = factory.agent_from_yaml(DESCRIPTION).unwrap();
    let description = agent.info().description.as_deref();
    assert_eq!(description, Some("Description from env"));
}

fn key(allowed: &AllowedValues) -> Option<Secret> {
    let value = from_yaml(API_KEY).unwrap();
    let agent = AgentDefinition::from_value(&value, allowed).unwrap();
    match agent.model.unwrap().connection.unwrap().kind {
        ConnectionKind::ApiKey { key, .. } => key,
        other => panic!("{other:?}"),
    }
}

#[test]
fn test_agent_factory_safe_mode_with_api_key_connection() {
    let key = key(&AllowedValues::none());
    assert_eq!(key, Some("=Env.MY_API_KEY".into()));
}

#[test]
fn test_agent_factory_safe_mode_false_resolves_api_key() {
    let key = key(&allowed(&["MY_API_KEY"]));
    assert_eq!(key, Some("secret-key-123".into()));
}
