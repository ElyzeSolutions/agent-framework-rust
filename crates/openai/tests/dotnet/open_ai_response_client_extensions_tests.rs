//! `OpenAIResponseClientExtensionsTests.cs`

use agent_framework_core::ChatOptions;
use serde_json::json;

use crate::requests::body_of;

/// Without `store: false` the service keeps the conversation.
#[test]
fn as_i_chat_client_with_stored_output_disabled_default_configures_stored_output_disabled_with_reasoning_encrypted_content()
 {
    let sent = body_of(ChatOptions {
        store: Some(false),
        ..ChatOptions::default()
    });
    assert_eq!(sent["store"], false);
    assert_eq!(sent["include"], json!(["reasoning.encrypted_content"]));
}
