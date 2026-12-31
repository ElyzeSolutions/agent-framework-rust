//! `Extensions/AnthropicBetaServiceExtensionsTests.cs`
//!
//! .NET has a second client for the beta path. Rust has one client, so the test takes the other way to the service: a stream.

use agent_framework_core::ChatOptions;
use agent_framework_testkit::Play;
use serde_json::json;

use crate::requests::{Service, client_of, message};

#[tokio::test]
async fn create_ai_agent_with_explicit_max_tokens_uses_provided_value_async() {
    let start = json!({"type": "message_start", "message": message(json!([]), "end_turn")});
    let service = Service::streams([vec![start, json!({"type": "message_stop"})]]);
    let options = ChatOptions {
        max_tokens: Some(8192),
        ..ChatOptions::default()
    };
    let play = Play::with_client(client_of(&service), options);
    play.stream().await.end.unwrap();
    let body = &service.bodies()[0];
    assert_eq!(
        (&body["max_tokens"], &body["stream"]),
        (&json!(8192), &json!(true))
    );
}
