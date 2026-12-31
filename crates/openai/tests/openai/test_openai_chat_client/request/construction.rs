//! Making a client.

use std::sync::{Arc, Weak};
use std::time::Duration;

use agent_framework_core::ChatClient;
use agent_framework_core::types::ErrorKind;
use agent_framework_openai::client::{Environment, OpenAiChatClient, token_from};
use http::{HeaderMap, HeaderValue};
use serde_json::to_value;

use crate::requests::{Service, builder, client_of, hello, send};

fn environment() -> Environment {
    Environment::empty()
        .with("OPENAI_API_KEY", "test-dummy-key")
        .with("OPENAI_ORG_ID", "test_org_id")
        .with("OPENAI_MODEL", "test_model")
}

fn from(environment: Environment) -> OpenAiChatClient {
    let builder = OpenAiChatClient::builder().environment(environment);
    builder.build().unwrap()
}

fn is_chat_client(_: &impl ChatClient) {}

fn test_headers() -> HeaderMap {
    let value = HeaderValue::from_static("test-guid");
    HeaderMap::from_iter([("x-unit-test".parse().unwrap(), value)])
}

/// Rust closes a connection when nobody holds it any more. A client holds the connection that it opened, and nothing else.
#[test]
fn test_openai_chat_client_context_ownership() {
    for is_azure in [false, true] {
        let own = Arc::new(Service::new());
        let opened: Weak<Service> = Arc::downgrade(&own);
        let builder = builder().model("test-model").connect_with(move |_| Ok(own));
        let credential = Arc::new(token_from(async || Ok("token".to_owned())));
        let builder = if is_azure {
            builder
                .azure_endpoint("https://test.openai.azure.com")
                .credential(Arc::clone(&credential))
        } else {
            builder.api_key("test-key")
        };
        let client = builder.build().unwrap();
        let other = client.clone();
        drop(client);
        assert!(opened.upgrade().is_some());
        let settings = to_value(other.service()).unwrap();
        drop(other);
        assert!(opened.upgrade().is_none());
        assert_eq!(Arc::strong_count(&credential), 1);
        assert!(settings.get("transport").is_none());
    }

    let given = Service::new();
    let _ = send(&client_of(&given), hello(<_>::default()));
    let _ = send(&client_of(&given), hello(<_>::default()));
    assert_eq!(given.requests().len(), 2);
}

#[test]
fn test_init() {
    let client = from(environment());
    assert_eq!(client.model(), Some("test_model"));
    is_chat_client(&client);
}

#[test]
fn test_service_url() {
    let builder = builder().model("test-model").api_key("test-key");
    let client = builder
        .base_url("http://localhost:1234/v1")
        .build()
        .unwrap();
    assert_eq!(client.service_url(), "http://localhost:1234/v1/");
}

#[test]
fn test_raw_openai_chat_client_accepts_preconfigured_client_with_timeout() {
    let service = Service::new();
    let builder = builder().model("test-model").transport(service.clone());
    let client = builder.timeout(Duration::from_secs(30)).build().unwrap();
    let _ = send(&client, hello(<_>::default()));
    let silence = service.request().call.idle_timeout;
    assert_eq!(silence, Some(Duration::from_secs(30)));
}

#[test]
fn test_init_prefers_openai_chat_model() {
    let client = from(environment().with("OPENAI_CHAT_MODEL", "test_chat_model"));
    assert_eq!(client.model(), Some("test_chat_model"));
}

#[test]
fn test_init_model_constructor() {
    let builder = OpenAiChatClient::builder().environment(environment());
    let client = builder.model("own_model").build().unwrap();
    assert_eq!(client.model(), Some("own_model"));
    is_chat_client(&client);
}

#[test]
fn test_init_with_default_header() {
    let service = Service::new();
    let seen = service.clone();
    let client = OpenAiChatClient::builder()
        .environment(environment())
        .headers(test_headers())
        .connect_with(|_| Ok(service))
        .build()
        .unwrap();
    assert_eq!(client.model(), Some("test_model"));
    let _ = send(&client, hello(<_>::default()));
    assert_eq!(seen.request().headers["x-unit-test"], "test-guid");
}

#[test]
fn test_init_with_empty_model() {
    let environment = Environment::empty()
        .with("OPENAI_API_KEY", "test-dummy-key")
        .with("OPENAI_ORG_ID", "test_org_id");
    let builder = OpenAiChatClient::builder().environment(environment);
    let error = builder.build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
}

#[test]
fn test_init_with_empty_api_key() {
    let environment = Environment::empty()
        .with("OPENAI_ORG_ID", "test_org_id")
        .with("OPENAI_MODEL", "test_model");
    let builder = OpenAiChatClient::builder().environment(environment);
    let error = builder.model("test_model").build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
}

/// The settings show the names of the headers. A value can be a secret, so it is not there.
#[test]
fn test_serialize() {
    let mut headers = test_headers();
    headers.insert("user-agent", HeaderValue::from_static("my-program"));
    let builder = builder().model("test_model").api_key("test-dummy-key");
    let client = builder.headers(headers).build().unwrap();
    let settings = to_value(client.service()).unwrap();
    assert_eq!(settings["model"], "test_model");
    assert_eq!(settings["header_names"], serde_json::json!(["x-unit-test"]));
    let text = settings.to_string();
    assert!(!text.contains("test-guid") && !text.contains("test-dummy-key"));
}

#[test]
fn test_serialize_with_org_id() {
    let builder = builder().model("test_model").api_key("test-dummy-key");
    let client = builder.org_id("test_org_id").build().unwrap();
    let settings = to_value(client.service()).unwrap();
    assert_eq!(settings["model"], "test_model");
    assert_eq!(settings["org_id"], "test_org_id");
    assert!(settings.get("header_names").is_none());
}

#[test]
fn test_with_callable_api_key() {
    let service = Service::new();
    let seen = service.clone();
    let client = builder()
        .model("gpt-4o")
        .api_key_provider(token_from(async || Ok("test-api-key-123".to_owned())))
        .connect_with(|_| Ok(service))
        .build()
        .unwrap();
    assert_eq!(client.model(), Some("gpt-4o"));
    let _ = send(&client, hello(<_>::default()));
    let sent = seen.request();
    assert_eq!(sent.headers["authorization"], "Bearer test-api-key-123");
}
