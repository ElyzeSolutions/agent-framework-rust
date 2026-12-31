//! `packages/openai/tests/openai/test_openai_chat_completion_client_azure.py`. The tests of Python that call the real service are not
//! here.

use std::sync::Arc;

use agent_framework_core::ChatClient;
use agent_framework_core::types::ErrorKind;
use agent_framework_openai::client::{Environment, token_from};
use agent_framework_openai::completions::{
    OpenAiChatCompletionClient, OpenAiChatCompletionClientBuilder,
};

use crate::completions::send;
use crate::requests::{Service, hello};
use crate::test_openai_chat_client_azure::{Asked, ENDPOINT, environment, with_openai};

fn builder(environment: Environment) -> OpenAiChatCompletionClientBuilder {
    OpenAiChatCompletionClient::builder().environment(environment)
}

fn assert_azure(client: &OpenAiChatCompletionClient, model: &str) {
    assert_eq!(client.info().provider, "azure.ai.openai");
    assert_eq!(client.model(), Some(model));
    assert_eq!(client.service().azure_endpoint.as_deref(), Some(ENDPOINT));
}

fn assert_openai(client: &OpenAiChatCompletionClient) {
    assert_eq!(client.info().provider, "openai");
    assert_eq!(client.model(), Some("gpt-5"));
    assert_eq!(client.service().azure_endpoint, None);
}

#[test]
fn test_init_with_azure_endpoint() {
    let service = Service::new();
    let seen = service.clone();
    let builder = builder(environment(&[])).azure_endpoint(ENDPOINT);
    let client = builder.connect_with(|_| Ok(service)).build().unwrap();
    assert_azure(&client, "test_chat_deployment");
    let version = client.service().api_version.as_deref();
    assert_eq!(version, Some("2024-12-01-preview"));
    let _ = send(&client, hello(<_>::default()));
    let sent = seen.request();
    assert_eq!(client.service_url(), format!("{ENDPOINT}/openai/"));
    let path = "deployments/test_chat_deployment/chat/completions?api-version=2024-12-01-preview";
    assert_eq!(sent.path, path);
    assert_eq!(sent.headers["api-key"], "test_api_key");
}

#[test]
fn test_init_auto_detects_azure_env() {
    let client = builder(environment(&[])).build().unwrap();
    assert_azure(&client, "test_chat_deployment");
}

#[test]
fn test_openai_api_key_wins_over_azure_env() {
    let client = builder(with_openai(environment(&[]))).build().unwrap();
    assert_openai(&client);
}

#[test]
fn test_explicit_credential_wins_over_openai_api_key() {
    let client = builder(with_openai(environment(&[])))
        .credential(token_from(async || Ok("token".to_owned())))
        .build()
        .unwrap();
    assert_azure(&client, "test_chat_deployment");
}

const OWN_MODEL: &str = "AZURE_OPENAI_CHAT_COMPLETION_MODEL";

#[test]
fn test_init_falls_back_to_generic_azure_deployment_env() {
    let client = builder(environment(&[OWN_MODEL])).build().unwrap();
    assert_azure(&client, "test_deployment");
}

/// A model of `OpenAI` is not the name of a deployment at Azure.
fn assert_model_does_not_count(name: &str) {
    let environment = environment(&[OWN_MODEL, "AZURE_OPENAI_MODEL"]);
    let error = builder(environment.with(name, "gpt-5")).build();
    let error = error.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
    let text = "Azure OpenAI client requires a model";
    assert!(error.message().contains(text), "{error}");
}

#[test]
fn test_init_does_not_fall_back_to_openai_chat_model_for_azure_env() {
    assert_model_does_not_count("OPENAI_CHAT_COMPLETION_MODEL");
}

#[test]
fn test_init_does_not_fall_back_to_openai_model_for_azure_env() {
    assert_model_does_not_count("OPENAI_MODEL");
}

#[test]
fn test_init_with_credential_wraps_async_token_credential() {
    let scopes = Arc::default();
    let client = builder(with_openai(environment(&["AZURE_OPENAI_API_KEY"])))
        .credential(Asked(Arc::clone(&scopes)))
        .connect_with(|_| Ok(Service::new()))
        .build()
        .unwrap();
    assert_azure(&client, "test_chat_deployment");
    let _ = send(&client, hello(<_>::default()));
    let scope = "https://cognitiveservices.azure.com/.default";
    assert_eq!(*scopes.lock().unwrap(), [scope]);
}

#[test]
fn test_openai_base_url_wins_over_azure_aliases() {
    let url = "https://custom-openai-endpoint.com/v1";
    let environment = with_openai(environment(&[])).with("OPENAI_BASE_URL", url);
    let client = builder(environment).build().unwrap();
    assert_openai(&client);
    assert_eq!(client.service_url(), format!("{url}/"));
}
