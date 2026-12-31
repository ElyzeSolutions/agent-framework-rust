//! `Extensions/AnthropicClientExtensionsTests.cs`

use agent_framework_core::ChatOptions;
use agent_framework_testkit::Play;

use crate::requests::{Service, client_of};

/// The options of a run win over the 1024 tokens that the client asks for by itself.
#[tokio::test]
async fn create_ai_agent_with_explicit_max_tokens_uses_provided_value_async() {
    let service = Service::new();
    let options = ChatOptions {
        max_tokens: Some(8192),
        ..ChatOptions::default()
    };
    let play = Play::with_client(client_of(&service), options);
    play.whole().await.unwrap();
    assert_eq!(service.bodies()[0]["max_tokens"], 8192);
}
