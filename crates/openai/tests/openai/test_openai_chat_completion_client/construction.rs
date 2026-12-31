//! Making a client.

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::ErrorKind;
use agent_framework_core::{ChatClient, Instructions};
use agent_framework_openai::client::Environment;
use agent_framework_openai::completions::{
    OpenAiChatCompletionClient, OpenAiChatCompletionClientBuilder,
};
use http::{HeaderMap, HeaderValue};
use serde_json::{json, to_value};

use crate::completions::{self, send};
use crate::requests::{Service, hello};

fn environment() -> Environment {
    Environment::empty()
        .with("OPENAI_API_KEY", "test-dummy-key")
        .with("OPENAI_ORG_ID", "test_org_id")
        .with("OPENAI_MODEL", "test_model")
}

fn from(environment: Environment) -> OpenAiChatCompletionClientBuilder {
    OpenAiChatCompletionClient::builder().environment(environment)
}

fn is_chat_client(_: &impl ChatClient) {}

fn test_headers() -> HeaderMap {
    let value = HeaderValue::from_static("test-guid");
    HeaderMap::from_iter([("x-unit-test".parse().unwrap(), value)])
}

/// Python also has a raw client. Here the layers are around the client, so there is one kind.
#[test]
fn test_agent_accepts_openai_chat_completion_clients() {
    let agent = ChatAgent::builder(completions::client()).instructions("test agent");
    let agent = agent.build().unwrap();
    assert_eq!(agent.client().info().model.as_deref(), Some("test-model"));
    let instructions = agent.options().instructions.clone();
    assert_eq!(instructions, Some(Instructions::Text("test agent".into())));
}

#[test]
fn test_init() {
    let client = from(environment()).build().unwrap();
    assert_eq!(client.model(), Some("test_model"));
    is_chat_client(&client);
}

#[test]
fn test_init_prefers_openai_chat_model() {
    let environment = environment().with("OPENAI_CHAT_COMPLETION_MODEL", "test_chat_model");
    let client = from(environment).build().unwrap();
    assert_eq!(client.model(), Some("test_chat_model"));
}

#[test]
fn test_init_model_constructor() {
    let client = from(environment()).model("test_model_2").build().unwrap();
    assert_eq!(client.model(), Some("test_model_2"));
    is_chat_client(&client);
}

#[test]
fn test_init_with_default_header() {
    let service = Service::new();
    let builder = from(environment()).headers(test_headers());
    let seen = service.clone();
    let client = builder.connect_with(|_| Ok(seen)).build().unwrap();
    assert_eq!(client.model(), Some("test_model"));
    is_chat_client(&client);
    let _ = send(&client, hello(<_>::default()));
    assert_eq!(service.request().headers["x-unit-test"], "test-guid");
}

#[test]
fn test_init_base_url() {
    let builder = from(environment()).base_url("http://localhost:1234/v1");
    let client = builder.build().unwrap();
    assert_eq!(client.service_url(), "http://localhost:1234/v1/");
}

#[test]
fn test_init_base_url_from_settings_env() {
    let url = "https://custom-openai-endpoint.com/v1";
    let environment = environment()
        .with("OPENAI_MODEL", "gpt-5")
        .with("OPENAI_BASE_URL", url);
    let client = from(environment).build().unwrap();
    assert_eq!(client.model(), Some("gpt-5"));
    assert_eq!(client.service_url(), format!("{url}/"));
}

#[test]
fn test_init_with_empty_model() {
    let environment = Environment::empty().with("OPENAI_API_KEY", "test-dummy-key");
    let error = from(environment).build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
}

#[test]
fn test_init_with_empty_api_key() {
    let environment = Environment::empty().with("OPENAI_MODEL", "test_model");
    let error = from(environment).model("test_model").build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
}

/// Python makes a client from a dictionary and back. Here a program can write down the settings, without a secret.
#[test]
fn test_serialize() {
    let client = from(environment()).headers(test_headers()).build();
    let settings = to_value(client.unwrap().service()).unwrap();
    assert_eq!(settings["model"], "test_model");
    assert_eq!(settings["header_names"], json!(["x-unit-test"]));
    let text = settings.to_string();
    assert!(!text.contains("test-guid") && !text.contains("test-dummy-key"));
}

#[test]
fn test_serialize_with_org_id() {
    let client = from(environment()).build().unwrap();
    let settings = to_value(client.service()).unwrap();
    assert_eq!(settings["model"], "test_model");
    assert_eq!(settings["org_id"], "test_org_id");
    assert!(settings.get("header_names").is_none());
}
