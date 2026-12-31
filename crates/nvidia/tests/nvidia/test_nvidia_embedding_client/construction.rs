use std::sync::Arc;

use agent_framework_core::embedding::{EmbeddingClient as _, EmbeddingOptions};
use agent_framework_core::telemetry::FreshProcess;
use agent_framework_core::types::{Content, ErrorKind};
use agent_framework_core::{Environment, Secret};
use agent_framework_nvidia::{NvidiaEmbeddingClient, NvidiaSettings};
use serde_json::json;

use crate::service::{Service, builder};

/// A client from these variables, with a key.
fn from_env(variables: &[(&str, &str)]) -> NvidiaEmbeddingClient {
    let start = Environment::empty().with("NVIDIA_API_KEY", "test-key");
    let start = start.with("NVIDIA_EMBEDDING_MODEL", "from-env");
    let add = |all: Environment, (name, value): &(&str, &str)| all.with(*name, *value);
    let environment = variables.iter().fold(start, add);
    builder().environment(environment).build().unwrap()
}

#[test]
fn test_construction_from_env() {
    let model = "nvidia/nemotron-3-embed-1b";
    let client = from_env(&[("NVIDIA_EMBEDDING_MODEL", model)]);
    assert_eq!(client.model(), model);
}

/// A key of NVIDIA must not go to another service.
#[test]
fn test_defaults_to_the_nvidia_endpoint() {
    let client = from_env(&[("OPENAI_BASE_URL", "https://api.openai.com/v1")]);
    assert_eq!(client.service_url(), "https://integrate.api.nvidia.com/v1");
}

#[test]
fn test_base_url_override_from_env() {
    let client = from_env(&[("NVIDIA_BASE_URL", "http://localhost:8000/v1")]);
    assert_eq!(client.service_url(), "http://localhost:8000/v1");
}

#[test]
fn test_explicit_arguments_win_over_the_environment() {
    let environment = Environment::empty()
        .with("NVIDIA_EMBEDDING_MODEL", "from-env")
        .with("NVIDIA_API_KEY", "test-key")
        .with("NVIDIA_BASE_URL", "http://from-env/v1");
    let builder = builder().environment(environment);
    let client = builder.model("from-arg").base_url("http://from-arg/v1");
    let client = client.build().unwrap();
    assert_eq!(client.model(), "from-arg");
    assert_eq!(client.service_url(), "http://from-arg/v1");
}

#[test]
fn test_api_key_accepts_str_or_secretstring() {
    let text = builder().model("test-model").api_key("test-key");
    let secret = builder()
        .model("test-model")
        .api_key(Secret::from("test-key"));
    for builder in [text, secret] {
        assert_eq!(builder.build().unwrap().model(), "test-model");
    }
}

#[test]
fn test_missing_model_raises() {
    let error = builder().api_key("test-key").build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
    assert!(error.message().contains("model"));
}

#[test]
fn test_missing_api_key_raises_and_names_the_setting() {
    let error = builder().model("test-model").build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
    assert!(error.message().contains("NVIDIA_API_KEY"));
}

#[test]
fn test_injected_client_does_not_require_an_api_key() {
    let builder = builder().model("test-model").transport(Service::one());
    let client = builder.build().unwrap();
    assert!(client.service_url().contains("injected"));
}

/// The connection of the client goes away with it.
#[test]
fn test_close_closes_a_client_it_created() {
    let service = Arc::new(Service::one());
    let weak = Arc::downgrade(&service);
    let builder = builder().model("test-model").api_key("test-key");
    let client = builder.connect_with(|_| Ok(service)).build().unwrap();
    assert!(weak.upgrade().is_some());
    drop(client);
    assert!(weak.upgrade().is_none());
}

/// The connection of the program stays open when the client goes away.
#[test]
fn test_close_leaves_an_injected_client_open() {
    let service = Arc::new(Service::one());
    let builder = builder().model("test-model");
    let client = builder.transport(Arc::clone(&service)).build().unwrap();
    drop(client);
    assert_eq!(Arc::strong_count(&service), 1);
}

/// Saves the settings as JSON and makes the client again.
fn restored(client: &NvidiaEmbeddingClient, url: &str) -> NvidiaEmbeddingClient {
    let saved = serde_json::to_value(client.settings()).unwrap();
    assert_eq!(saved, json!({"model": "test-model", "base_url": url}));
    let settings: NvidiaSettings = serde_json::from_value(saved).unwrap();
    let builder = builder().api_key("test-key").settings(settings);
    builder.build().unwrap()
}

#[test]
fn test_serialization_keeps_a_custom_endpoint() {
    let url = "http://nim.local:8000/v1";
    let builder = builder().model("test-model").api_key("test-key");
    let client = builder.base_url(url).build().unwrap();
    assert_eq!(restored(&client, url).service_url(), url);
}

#[test]
fn test_serialization_keeps_an_injected_clients_endpoint() {
    let url = "http://injected/v1";
    let builder = builder().model("test-model").base_url(url);
    let client = builder.transport(Service::one()).build().unwrap();
    assert_eq!(restored(&client, url).service_url(), url);
}

#[tokio::test]
async fn test_provider_identity() {
    let process = FreshProcess::start();
    let client = builder().model("test-model").transport(Service::one());
    let client = client.build().unwrap();
    let texts = [Content::text("hello")];
    client
        .embed(&texts, &EmbeddingOptions::new())
        .await
        .unwrap();
    assert_eq!(process.token(), Some(format!("v1.{:x}", 1_u128 << 89)));
    let info = client.info();
    assert_eq!(info.provider.as_deref(), Some("nvidia"));
    assert_eq!(info.default_model.as_deref(), Some("test-model"));
}
