//! `AddConversationMessage`.

use serde_json::{Value as Json, json};

use crate::conversations::said;
use crate::support::flow::run;

/// Adds a message for each role. The message in the variable and the one in the conversation are the same.
async fn add(fields: Json, conversation: &str) {
    for (role, expected) in [("User", "user"), ("Agent", "assistant")] {
        let text = format!("Hello from {role}");
        let mut action = json!({
            "kind": "AddConversationMessage",
            "message": "Local.TestMessage",
            "role": role,
            "content": [{"type": "Text", "value": text}],
        });
        let all = action.as_object_mut().unwrap();
        all.extend(fields.as_object().unwrap().clone());
        let ran = run(json!([action])).await;
        let message = ran.get("Local.TestMessage");
        assert_eq!(said(&json!([message])), [(expected, text.as_str())]);
        assert_ne!(message["message_id"], Json::Null);
        let messages = if conversation == "own" {
            ran.get("Conversation.messages")
        } else {
            assert_eq!(ran.get("Conversation.messages"), &json!([]));
            &ran.get("System.conversations")[conversation]["messages"]
        };
        assert_eq!(messages, &json!([message]));
        let metadata = &fields["metadata"];
        if !metadata.is_null() {
            assert_eq!(&message["additional_properties"], metadata);
        }
    }
}

#[tokio::test]
async fn add_message_successfully_async() {
    add(
        json!({"conversationId": "TestConversationId"}),
        "TestConversationId",
    )
    .await;
}

#[tokio::test]
async fn add_message_to_workflow_async() {
    add(json!({"conversationId": "=System.ConversationId"}), "own").await;
}

#[tokio::test]
async fn add_message_with_metadata_async() {
    let metadata = json!({"Key1": "Value1", "Key2": "Value2"});
    let fields = json!({"conversationId": "TestConversationId", "metadata": metadata});
    add(fields, "TestConversationId").await;
}
