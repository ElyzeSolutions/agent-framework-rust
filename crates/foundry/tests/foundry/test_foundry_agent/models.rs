use agent_framework_agent::ChatAgent;
use agent_framework_core::{ChatClient as _, ChatOptions, Environment};
use agent_framework_foundry::FoundryAgentClient;

use crate::agents::{body_with, named};
use crate::foundry::{given, send};
use crate::requests::{Service, hello};

/// A client that sees this variable. No setting of an agent can have a model.
fn client(name: &str, is_preview: bool) -> FoundryAgentClient {
    client_of(&Service::new(), name, is_preview)
}

fn client_of(service: &Service, name: &str, is_preview: bool) -> FoundryAgentClient {
    let environment = Environment::empty().with(name, "gpt-4.1-from-env");
    let client = FoundryAgentClient::builder().environment(environment);
    let client = client.project(given(service)).agent_name("my-prompt-agent");
    let client = client.agent_version("1.0").allow_preview(is_preview);
    client.build().unwrap()
}

fn has_no_model(name: &str, is_preview: bool) {
    let client = client(name, is_preview);
    assert_eq!(client.info().model, None);
    let body = body_with(&client, ChatOptions::default());
    assert_eq!(body.get("model"), None);
}

fn with_model(model: &str) -> ChatOptions {
    ChatOptions {
        model: Some(model.into()),
        ..ChatOptions::default()
    }
}

#[test]
fn test_client_model_not_set_from_openai_chat_model() {
    has_no_model("OPENAI_CHAT_MODEL", false);
    has_no_model("FOUNDRY_MODEL", false);
}

#[test]
fn test_client_model_not_set_from_openai_model() {
    has_no_model("OPENAI_MODEL", false);
}

#[test]
fn test_azure_openai_chat_model_does_not_leak() {
    has_no_model("AZURE_OPENAI_CHAT_MODEL", false);
}

#[test]
fn test_azure_openai_model_does_not_leak() {
    has_no_model("AZURE_OPENAI_MODEL", false);
}

#[test]
fn test_allow_preview_client_model_not_set_from_env() {
    has_no_model("OPENAI_CHAT_MODEL", true);
}

#[test]
fn test_agent_default_options_not_polluted_by_openai_chat_model() {
    let agent = ChatAgent::builder(client("OPENAI_CHAT_MODEL", false)).instructions("test");
    assert_eq!(agent.build().unwrap().options().model, None);
}

#[test]
fn test_explicit_model_in_agent_default_options_survives() {
    let agent = ChatAgent::builder(client("OPENAI_CHAT_MODEL", false)).instructions("test");
    let agent = agent.options(&with_model("gpt-5.4")).build().unwrap();
    assert_eq!(agent.options().model.as_deref(), Some("gpt-5.4"));
}

#[test]
fn test_explicit_model_in_as_agent_default_options_survives() {
    let client = client("OPENAI_CHAT_MODEL", false);
    let agent = client.as_agent(|agent| {
        let agent = agent.instructions("test");
        agent.options(&with_model("gpt-5.4"))
    });
    let agent = agent.unwrap();
    let options = agent.chat_agent().options();
    assert_eq!(options.model.as_deref(), Some("gpt-5.4"));
}

#[test]
fn test_allow_preview_binds_agent_name_to_get_openai_client() {
    let service = Service::new();
    let client = named(&service).allow_preview(true).build().unwrap();
    assert!(client.is_preview());
    send(&client, hello(ChatOptions::default())).unwrap();
    let path = "agents/test-agent/endpoint/protocols/openai/responses?api-version=v1";
    assert_eq!(service.request().path, path);
}

#[test]
fn test_allow_preview_get_response_executes_successfully_with_empty_model() {
    let service = Service::new();
    let client = client_of(&service, "OPENAI_CHAT_MODEL", true);
    let answer = send(&client, hello(ChatOptions::default())).unwrap();
    assert_eq!(answer.response_id.as_deref(), Some("resp_test"));
    let body = service.body();
    assert_eq!(
        (body.get("model"), body.get("agent_reference")),
        (None, None)
    );
}

#[test]
fn test_env_model_is_stripped_from_agent_reference_payload() {
    for is_preview in [false, true] {
        let client = client("OPENAI_CHAT_MODEL", is_preview);
        assert_eq!(body_with(&client, with_model("")).get("model"), None);
    }
}

#[test]
fn test_continuation_turn_strips_empty_model() {
    let mut options = with_model("");
    options.conversation_id = Some("resp_123".into());
    let body = body_with(&client("OPENAI_CHAT_MODEL", false), options);
    assert_eq!(body.get("model"), None);
    assert_eq!(body["previous_response_id"], "resp_123");
}
