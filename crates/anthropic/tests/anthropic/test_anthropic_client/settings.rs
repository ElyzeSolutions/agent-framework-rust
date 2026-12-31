//! Settings, and how a client is made.

use agent_framework_anthropic::client::{AnthropicClient, AnthropicClientBuilder, Environment};
use agent_framework_core::types::ErrorKind;
use agent_framework_core::{ChatClient, ChatOptions};

use crate::requests::{MODEL, Service, builder, client, client_of, hello, run, whole};

fn environment() -> Environment {
    Environment::empty()
        .with("ANTHROPIC_API_KEY", "test-api-key-12345")
        .with("ANTHROPIC_CHAT_MODEL", MODEL)
}

fn with_url() -> Environment {
    environment().with("ANTHROPIC_BASE_URL", "https://env-base-url.example.com")
}

/// The key that a client sends.
fn key(builder: AnthropicClientBuilder) -> (AnthropicClient, String) {
    let service = Service::new();
    let own = service.clone();
    let client = builder.connect_with(move |_| Ok(own)).build().unwrap();
    run(async {
        client
            .respond(whole(hello(ChatOptions::default())))
            .finish()
            .await
    })
    .unwrap();
    let request = service.request();
    let key = request.headers["x-api-key"].to_str().unwrap().to_owned();
    (client, key)
}

#[test]
fn test_anthropic_settings_init() {
    let (client, key) = key(AnthropicClient::builder().environment(environment()));
    assert_eq!(key, "test-api-key-12345");
    assert_eq!(client.model(), Some(MODEL));
}

#[test]
fn test_anthropic_settings_init_with_explicit_values() {
    let builder = AnthropicClient::builder()
        .environment(environment())
        .api_key("custom-api-key")
        .model("claude-3-opus-20240229");
    let (client, key) = key(builder);
    assert_eq!(key, "custom-api-key");
    assert!(!format!("{client:?} {:?}", client.service()).contains("custom-api-key"));
    assert_eq!(client.model(), Some("claude-3-opus-20240229"));
}

#[test]
fn test_anthropic_settings_missing_api_key() {
    let environment = Environment::empty().with("ANTHROPIC_CHAT_MODEL", MODEL);
    let service = Service::new();
    let builder = AnthropicClient::builder().environment(environment.clone());
    let error = builder.build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
    // The model is still there.
    let builder = AnthropicClient::builder().environment(environment);
    let client = builder.transport(service).build().unwrap();
    assert_eq!(client.model(), Some(MODEL));
}

#[test]
fn test_anthropic_client_init_with_client() {
    let service = Service::new();
    let client = client_of(&service);
    assert_eq!(client.model(), Some(MODEL));
    let request = whole(hello(ChatOptions::default()));
    run(async { client.respond(request).finish().await }).unwrap();
    assert_eq!(service.requests().len(), 1);
}

#[test]
fn test_anthropic_client_init_auto_create_client() {
    let (client, key) = key(builder().api_key("test-api-key-12345").model(MODEL));
    assert_eq!(key, "test-api-key-12345");
    assert_eq!(client.model(), Some(MODEL));
}

#[test]
fn test_anthropic_client_init_with_base_url() {
    let builder = AnthropicClient::builder().environment(environment());
    let client = builder
        .base_url("https://custom-anthropic-endpoint.com")
        .build();
    let client = client.unwrap();
    assert_eq!(
        client.service_url(),
        "https://custom-anthropic-endpoint.com/"
    );
}

#[test]
fn test_anthropic_client_init_base_url_from_env() {
    let builder = AnthropicClient::builder().environment(with_url());
    let client = builder.build().unwrap();
    assert_eq!(client.service_url(), "https://env-base-url.example.com/");
}

#[test]
fn test_anthropic_client_init_explicit_base_url_wins_over_env() {
    let builder = AnthropicClient::builder().environment(with_url());
    let client = builder
        .base_url("https://explicit-endpoint.example.com")
        .build();
    let client = client.unwrap();
    assert_eq!(
        client.service_url(),
        "https://explicit-endpoint.example.com/"
    );
}

#[test]
fn test_anthropic_client_init_missing_api_key() {
    let error = builder().model(MODEL).build().unwrap_err();
    assert!(error.to_string().contains("Anthropic API key is required"));
}

#[test]
fn test_anthropic_client_service_url() {
    assert_eq!(client().service_url(), "https://api.anthropic.com/");
}
