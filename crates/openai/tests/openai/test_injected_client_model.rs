//! `packages/openai/tests/openai/test_injected_client_model.py`, for the client of the Responses API.
//!
//! Python gets a ready client of the OpenAI package. Here the program gives a transport.

use agent_framework_openai::client::{Environment, OpenAiChatClient, OpenAiChatClientBuilder};

use crate::requests::{Service, hello, send};
use crate::test_openai_chat_client_azure::environment;

fn azure() -> OpenAiChatClientBuilder {
    OpenAiChatClient::builder().environment(environment(&[]))
}

fn openai() -> OpenAiChatClientBuilder {
    let environment = Environment::empty()
        .with("OPENAI_API_KEY", "test-dummy-key")
        .with("OPENAI_MODEL", "test_model")
        .with("OPENAI_CHAT_MODEL", "openai-specific")
        .with("AZURE_OPENAI_CHAT_MODEL", "azure-chat")
        .with("AZURE_OPENAI_MODEL", "azure-generic");
    OpenAiChatClient::builder().environment(environment)
}

/// Makes the client and checks its model, also in the request.
fn assert_model(builder: OpenAiChatClientBuilder, service: &Service, model: &str) {
    let client = builder.build().unwrap();
    assert_eq!(client.model(), Some(model));
    let _ = send(&client, hello(<_>::default()));
    assert_eq!(service.body()["model"], model);
}

fn deployment() -> String {
    "client-deployment".to_owned()
}

#[test]
fn test_injected_azure_deployment_wins_over_environment() {
    let service = Service::new();
    let builder = azure().azure_transport(service.clone(), Some(deployment()));
    assert_model(builder, &service, "client-deployment");
}

#[test]
fn test_explicit_model_wins_over_injected_deployment_and_environment() {
    let service = Service::new();
    let builder = azure().azure_transport(service.clone(), Some(deployment()));
    assert_model(
        builder.model("explicit-deployment"),
        &service,
        "explicit-deployment",
    );
}

#[test]
fn test_injected_azure_client_without_deployment_keeps_environment_fallback() {
    let service = Service::new();
    let builder = azure().azure_transport(service.clone(), None);
    assert_model(builder, &service, "test_responses_deployment");
}

#[test]
fn test_injected_openai_client_uses_openai_environment() {
    let service = Service::new();
    assert_model(
        openai().transport(service.clone()),
        &service,
        "openai-specific",
    );
}

#[test]
fn test_explicit_model_wins_for_injected_openai_client() {
    let service = Service::new();
    let builder = openai().transport(service.clone()).model("explicit-model");
    assert_model(builder, &service, "explicit-model");
}
