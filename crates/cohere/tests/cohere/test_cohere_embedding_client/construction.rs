use std::sync::Arc;

use agent_framework_cohere::COHERE_URL;
use agent_framework_core::Environment;
use agent_framework_core::embedding::EmbeddingClient as _;
use agent_framework_core::types::ErrorKind;
use http::{HeaderMap, HeaderValue};

use crate::service::{Service, builder, embed};

#[test]
fn test_requires_model() {
    let error = builder().api_key("k").build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
    assert!(error.message().contains("embedding_model"));
}

#[test]
fn test_requires_api_key_without_client() {
    let error = builder().model("embed-v4.0").build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
    assert!(error.message().contains("api_key"));
}

#[tokio::test]
async fn test_settings_from_env() {
    let environment = Environment::empty()
        .with("COHERE_API_KEY", "env-key")
        .with("COHERE_EMBEDDING_MODEL", "embed-v4.0")
        .with("COHERE_BASE_URL", "https://custom.cohere.test");
    let service = Service::good();
    let own = service.clone();
    let builder = builder().environment(environment);
    let client = builder.connect_with(|_| Ok(own)).build().unwrap();
    assert_eq!(client.model(), "embed-v4.0");
    assert_eq!(client.service_url(), "https://custom.cohere.test");
    embed(&client, "hello").await.unwrap();
    let headers = &service.requests()[0].headers;
    assert_eq!(headers["authorization"], "Bearer env-key");
}

#[test]
fn test_default_base_url_and_provider_name() {
    let client = builder().model("embed-v4.0").api_key("k").build().unwrap();
    assert_eq!(client.service_url(), COHERE_URL);
    assert_eq!(client.info().provider.as_deref(), Some("cohere"));
}

/// The connection of the program stays open when the client goes away.
#[test]
fn test_injected_client_is_not_closed() {
    let service = Arc::new(Service::good());
    let builder = builder().model("embed-v4.0");
    let client = builder.transport(Arc::clone(&service)).build().unwrap();
    assert_eq!(client.service_url(), "https://cohere.test");
    drop(client);
    assert_eq!(Arc::strong_count(&service), 1);
}

/// The connection of the client goes away with it.
#[test]
fn test_owned_client_is_closed() {
    let service = Arc::new(Service::good());
    let weak = Arc::downgrade(&service);
    let builder = builder().model("embed-v4.0").api_key("k");
    let client = builder.connect_with(|_| Ok(service)).build().unwrap();
    assert!(weak.upgrade().is_some());
    drop(client);
    assert!(weak.upgrade().is_none());
}

#[tokio::test]
async fn test_user_agent_hook_respects_telemetry_opt_out() {
    let product = concat!("agent-framework-rust/", env!("CARGO_PKG_VERSION"));
    let both = format!("{product} my-app/7.3.2");
    for (disabled, expected) in [("false", both.as_str()), ("true", "my-app/7.3.2")] {
        let service = Service::good();
        let own = service.clone();
        let environment = Environment::empty();
        let environment = environment.with("AGENT_FRAMEWORK_USER_AGENT_DISABLED", disabled);
        let agent = HeaderValue::from_static("my-app/7.3.2");
        let headers = HeaderMap::from_iter([(http::header::USER_AGENT, agent)]);
        let builder = builder().environment(environment).headers(headers);
        let builder = builder.model("embed-v4.0").api_key("k");
        let client = builder.connect_with(|_| Ok(own)).build().unwrap();
        embed(&client, "hello").await.unwrap();
        assert_eq!(service.requests()[0].headers["user-agent"], expected);
    }
}
