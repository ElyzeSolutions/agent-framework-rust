//! `UserAgentPolicyTests.cs`

use agent_framework_core::telemetry::{FEATURE_MASK_DISABLED, FreshProcess, PRODUCT};
use agent_framework_core::{ChatOptions, Environment};
use agent_framework_openai::client::OpenAiChatClient;
use agent_framework_openai::completions::OpenAiChatCompletionClient;

use crate::completions;
use crate::requests::{Service, hello, send};

/// The `User-Agent` of the only request of one call to this address.
fn sent_to(address: &str, environment: Environment) -> String {
    let service = Service::new();
    let seen = service.clone();
    let client = OpenAiChatClient::builder()
        .environment(environment)
        .model("deployment")
        .api_key("test-key")
        .base_url(address)
        .connect_with(|_| Ok(service))
        .build()
        .unwrap();
    let _ = send(&client, hello(ChatOptions::default()));
    let agent = seen.request().headers["user-agent"].clone();
    agent.to_str().unwrap().to_owned()
}

/// The token of the `OpenAI` client alone.
fn with_token() -> String {
    format!("{PRODUCT} (feat=v1.{:x})", 1_u64 << 56)
}

#[test]
fn azure_open_ai_origin_accepts_approved_https_origins() {
    for address in [
        "https://openai.azure.com/",
        "https://resource.openai.azure.com/",
        "https://cognitiveservices.azure.com/",
        "https://resource.cognitiveservices.azure.com/",
        "https://services.ai.azure.com/",
        "https://project.services.ai.azure.com/",
        "https://RESOURCE.OPENAI.AZURE.COM./",
    ] {
        let _process = FreshProcess::start();
        let sent = sent_to(address, Environment::empty());
        assert_eq!(sent, with_token(), "{address}");
    }
}

#[test]
fn azure_open_ai_origin_rejects_non_azure_open_ai_origins() {
    for address in [
        "http://resource.openai.azure.com/",
        "https://resource.openai.azure.com.example.test/",
        "https://resource.openai.azure.com@example.test/",
        "https://notopenai.azure.com/",
        "https://inference.ai.azure.com/",
        "https://api.openai.com/",
        "https://example.com/",
    ] {
        let _process = FreshProcess::start();
        let sent = sent_to(address, Environment::empty());
        assert_eq!(sent, PRODUCT, "{address}");
    }
}

#[test]
fn azure_open_ai_responses_agent_emits_base_and_feature_user_agent_async() {
    let _process = FreshProcess::start();
    let sent = sent_to("https://resource.openai.azure.com/", Environment::empty());
    assert_eq!(sent, with_token());
}

/// The other API sends the same header.
#[test]
fn azure_open_ai_chat_agent_emits_base_and_feature_user_agent_async() {
    let _process = FreshProcess::start();
    let service = Service::new();
    let seen = service.clone();
    let client = OpenAiChatCompletionClient::builder()
        .environment(Environment::empty())
        .model("deployment")
        .api_key("test-key")
        .base_url("https://resource.openai.azure.com/")
        .connect_with(|_| Ok(service))
        .build()
        .unwrap();
    let _ = completions::send(&client, hello(ChatOptions::default()));
    let agent = seen.request().headers["user-agent"].clone();
    assert_eq!(agent.to_str().unwrap(), with_token());
}

#[test]
fn azure_open_ai_chat_agent_disabled_mask_emits_only_base_user_agent_async() {
    let _process = FreshProcess::start();
    let off = Environment::empty().with(FEATURE_MASK_DISABLED, "true");
    let sent = sent_to("https://resource.openai.azure.com/", off);
    assert_eq!(sent, PRODUCT);
}
