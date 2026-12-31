//! `FoundryChatClientTests.cs`: how a client is made, and what goes over the wire.

use agent_framework_core::ChatClient as _;
use agent_framework_foundry::FoundryChatClient;

use crate::foundry::given;
use crate::requests::Service;

#[test]
fn mode1_responses_agent_stamps_foundry_provider_name() {
    let client = FoundryChatClient::builder().model("gpt-4o-mini");
    let client = client.project(given(&Service::new())).build().unwrap();
    assert_eq!(client.info().provider, "azure.ai.foundry");
    assert_eq!(client.info().model.as_deref(), Some("gpt-4o-mini"));
}

#[test]
fn mode1_responses_agent_throws_on_empty_model_id() {
    let client = FoundryChatClient::builder().model("");
    let client = client.project(given(&Service::new())).build();
    let error = client.unwrap_err();
    assert!(error.message().contains("Model is required"), "{error}");
}
