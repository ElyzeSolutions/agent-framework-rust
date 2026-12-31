use std::sync::Arc;

use agent_framework_core::Environment;
use agent_framework_core::embedding::EmbeddingClient as _;
use agent_framework_core::types::ErrorKind;

use crate::service::{Service, embed, foundry, image};

const URL: &str = "https://custom.services.ai.azure.com/providers/cohere";

#[tokio::test]
async fn test_foundry_resource_builds_base_url() {
    let service = Service::good();
    let own = service.clone();
    let builder = foundry().resource("my-resource").api_key("foundry-key");
    let client = builder.connect_with(|_| Ok(own)).build().unwrap();
    let url = "https://my-resource.services.ai.azure.com/providers/cohere";
    assert_eq!(client.service_url(), url);
    assert_eq!(client.info().provider.as_deref(), Some("azure.ai.foundry"));
    embed(&client, "hello").await.unwrap();
    let headers = &service.requests()[0].headers;
    assert_eq!(headers["authorization"], "Bearer foundry-key");
}

#[test]
fn test_foundry_settings_from_env() {
    let environment = Environment::empty()
        .with("COHERE_EMBEDDING_MODEL", "embed-of-env")
        .with("COHERE_FOUNDRY_RESOURCE", "ignored")
        .with("COHERE_FOUNDRY_BASE_URL", URL)
        .with("COHERE_FOUNDRY_API_KEY", "env-key");
    let builder = foundry().model("").environment(environment);
    let client = builder.build().unwrap();
    assert_eq!(client.model(), "embed-of-env");
    assert_eq!(client.service_url(), URL);
}

#[test]
fn test_foundry_requires_endpoint() {
    let error = foundry().api_key("k").build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
    assert!(error.message().contains("resource"));
}

#[test]
fn test_foundry_requires_credential() {
    let error = foundry().resource("r").build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
    assert!(error.message().contains("credential"));
}

#[tokio::test]
async fn test_foundry_injected_client() {
    let service = Arc::new(Service::good());
    let builder = foundry().transport(Arc::clone(&service));
    let client = builder.build().unwrap();
    assert_eq!(embed(&client, image()).await.unwrap().len(), 1);
    assert_eq!(service.bodies()[0]["model"], "embed-v-4-0");
    drop(client);
    assert_eq!(Arc::strong_count(&service), 1);
}
