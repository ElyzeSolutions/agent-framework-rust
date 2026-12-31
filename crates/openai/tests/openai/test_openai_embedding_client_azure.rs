//! `packages/openai/tests/openai/test_openai_embedding_client_azure.py`. The tests of Python that call the real service are not here.

use std::sync::Arc;

use agent_framework_core::embedding::{EmbeddingClient as _, EmbeddingOptions};
use agent_framework_core::types::ErrorKind;
use agent_framework_openai::client::{Environment, token_from};
use agent_framework_openai::embeddings::{OpenAiEmbeddingClient, OpenAiEmbeddingClientBuilder};
use agent_framework_transport::TransportRequest;
use serde_json::json;

use crate::embeddings::{MODEL, answer, embed, service};
use crate::test_openai_chat_client_azure::{Asked, ENDPOINT, environment};

const OWN_MODEL: &str = "AZURE_OPENAI_EMBEDDING_MODEL";
const DEPLOYMENT: &str = "test_embedding_deployment";
const V1: &str = "https://myproject.openai.azure.com/openai/v1/";

fn builder(environment: Environment) -> OpenAiEmbeddingClientBuilder {
    OpenAiEmbeddingClient::builder().environment(environment)
}

fn with_openai(environment: Environment) -> Environment {
    environment
        .with("OPENAI_API_KEY", "test-dummy-key")
        .with("OPENAI_EMBEDDING_MODEL", MODEL)
}

fn assert_azure(client: &OpenAiEmbeddingClient, model: &str) {
    assert_eq!(client.service().provider, "azure.ai.openai");
    assert_eq!(client.model(), Some(model));
    assert_eq!(client.service().azure_endpoint.as_deref(), Some(ENDPOINT));
}

fn assert_openai(client: &OpenAiEmbeddingClient) {
    assert_eq!(client.service().provider, "openai");
    assert_eq!(client.model(), Some(MODEL));
    assert_eq!(client.service().azure_endpoint, None);
}

/// Makes the client and sends one request.
fn sent(builder: OpenAiEmbeddingClientBuilder) -> (OpenAiEmbeddingClient, TransportRequest) {
    let service = service(&answer(&[json!([0.1])]));
    let seen = service.clone();
    let client = builder.connect_with(|_| Ok(service)).build().unwrap();
    embed(&client, &["test"], &EmbeddingOptions::new()).unwrap();
    (client, seen.request())
}

#[test]
fn test_init_with_azure_endpoint() {
    let builder = builder(environment(&[])).azure_endpoint(ENDPOINT);
    let (client, request) = sent(builder.api_key("test_api_key"));
    assert_azure(&client, DEPLOYMENT);
    let info = client.info();
    assert_eq!(info.provider.as_deref(), Some("azure.ai.openai"));
    let version = client.service().api_version.as_deref();
    assert_eq!(version, Some("2024-12-01-preview"));
    let path = "deployments/test_embedding_deployment/embeddings?api-version=2024-12-01-preview";
    assert_eq!(request.path, path);
    assert_eq!(client.service_url(), format!("{ENDPOINT}/openai/"));
    assert_eq!(request.headers["api-key"], "test_api_key");
}

#[test]
fn test_init_auto_detects_azure_embedding_env() {
    let client = builder(environment(&[])).build().unwrap();
    assert_azure(&client, DEPLOYMENT);
}

#[test]
fn test_init_falls_back_to_generic_azure_deployment_env() {
    let client = builder(environment(&[OWN_MODEL])).build().unwrap();
    assert_azure(&client, "test_deployment");
}

/// A model of `OpenAI` is not the name of a deployment at Azure.
fn assert_model_does_not_count(name: &str, model: &str) {
    let environment = environment(&[OWN_MODEL, "AZURE_OPENAI_MODEL"]);
    let error = builder(environment.with(name, model)).build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
    let text = "Azure OpenAI client requires a model";
    assert!(error.message().contains(text), "{error}");
}

#[test]
fn test_init_does_not_fall_back_to_openai_embedding_model_for_azure_env() {
    assert_model_does_not_count("OPENAI_EMBEDDING_MODEL", MODEL);
}

#[test]
fn test_init_does_not_fall_back_to_openai_model_for_azure_env() {
    assert_model_does_not_count("OPENAI_MODEL", "gpt-5");
}

#[test]
fn test_openai_api_key_wins_over_azure_env() {
    let client = builder(with_openai(environment(&[]))).build().unwrap();
    assert_openai(&client);
}

#[test]
fn test_api_version_alone_does_not_override_openai_api_key() {
    let builder = builder(with_openai(environment(&[]))).api_version("2024-10-21");
    assert_openai(&builder.build().unwrap());
}

#[test]
fn test_explicit_credential_wins_over_openai_api_key() {
    let credential = token_from(async || Ok("token".to_owned()));
    let builder = builder(with_openai(environment(&[]))).credential(credential);
    assert_azure(&builder.build().unwrap(), DEPLOYMENT);
}

#[test]
fn test_init_with_credential_wraps_async_token_credential() {
    let scopes = Arc::default();
    let environment = with_openai(environment(&["AZURE_OPENAI_API_KEY"]));
    let (client, _) = sent(builder(environment).credential(Asked(Arc::clone(&scopes))));
    assert_azure(&client, DEPLOYMENT);
    let scope = "https://cognitiveservices.azure.com/.default";
    assert_eq!(*scopes.lock().unwrap(), [scope]);
}

#[test]
fn test_init_uses_default_azure_api_version() {
    let environment = environment(&["AZURE_OPENAI_API_VERSION"]);
    let (client, request) = sent(builder(environment).azure_endpoint(ENDPOINT));
    assert_azure(&client, DEPLOYMENT);
    let version = client.service().api_version.as_deref();
    assert_eq!(version, Some("2024-10-21"));
    assert!(request.path.ends_with("?api-version=2024-10-21"));
}

#[test]
fn test_openai_base_url_wins_over_azure_aliases() {
    let url = "https://custom-openai-endpoint.com/v1";
    let environment = with_openai(environment(&[])).with("OPENAI_BASE_URL", url);
    let client = builder(environment).build().unwrap();
    assert_openai(&client);
    assert_eq!(client.service_url(), format!("{url}/"));
}

/// This address of Azure works like the one of `OpenAI`: no version, no deployment in the path, and the key is a bearer token.
fn assert_like_openai(builder: OpenAiEmbeddingClientBuilder, key: &str) {
    let (client, request) = sent(builder.model("text-embedding-3-large"));
    assert_eq!(client.model(), Some("text-embedding-3-large"));
    assert_eq!(client.service().provider, "azure.ai.openai");
    assert_eq!(client.service_url(), V1);
    assert_eq!(request.path, "embeddings");
    assert_eq!(request.headers["authorization"], format!("Bearer {key}"));
}

#[test]
fn test_init_with_openai_v1_base_url_and_credential_uses_openai_client() {
    let builder = builder(Environment::empty()).base_url(V1);
    let credential = token_from(async || Ok("fake-token".to_owned()));
    assert_like_openai(builder.credential(credential), "fake-token");
}

#[test]
fn test_init_with_openai_v1_base_url_and_api_key_uses_openai_client() {
    let environment = Environment::empty()
        .with("AZURE_OPENAI_BASE_URL", V1)
        .with("AZURE_OPENAI_API_KEY", "test-api-key");
    assert_like_openai(builder(environment), "test-api-key");
}

#[test]
fn test_init_with_azure_endpoint_still_uses_azure_client() {
    let builder = builder(environment(&[])).azure_endpoint(ENDPOINT);
    let (_, request) = sent(builder.api_key("test_api_key"));
    assert!(request.path.starts_with("deployments/"));
    assert!(!request.headers.contains_key("authorization"));
}
