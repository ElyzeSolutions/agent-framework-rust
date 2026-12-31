//! `CopyConversationMessages`.

use serde_json::{Value as Json, json};

use crate::conversations::said;
use crate::support::flow::{after, run};

/// The messages of the conversation after a copy, and the ones of the workflow.
async fn copy(conversation: &str, messages: Json, expected: &[(&str, &str)]) {
    let before = json!({"Local.SourceMessages": messages});
    let mut seen = Vec::new();
    for messages in [messages.clone(), json!("=Local.SourceMessages")] {
        let action = json!({
            "kind": "CopyConversationMessages",
            "conversationId": conversation,
            "messages": messages,
        });
        let ran = run(after(before.clone(), json!([action]))).await;
        let own = ran.get("Conversation.messages").clone();
        if conversation.starts_with('=') {
            seen.push(own);
        } else {
            assert_eq!(own, json!([]));
            let messages = &ran.get("System.conversations")[conversation]["messages"];
            seen.push(messages.clone());
        }
    }
    for messages in &seen {
        let messages = if messages.is_null() {
            &json!([])
        } else {
            messages
        };
        assert_eq!(said(messages), expected);
    }
}

#[tokio::test]
async fn copy_messages_with_single_string_message_async() {
    let text = "Hello, how can I help you?";
    copy("TestConversationId", json!(text), &[("user", text)]).await;
}

#[tokio::test]
async fn copy_messages_with_single_record_message_async() {
    let message = json!({"role": "user", "text": "Test message content"});
    copy(
        "TestConversationId",
        message,
        &[("user", "Test message content")],
    )
    .await;
}

#[tokio::test]
async fn copy_messages_with_multiple_messages_async() {
    let messages = json!([
        {"role": "user", "text": "First message"},
        {"role": "assistant", "text": "Second message"},
        {"role": "user", "text": "Third message"},
    ]);
    let expected = [
        ("user", "First message"),
        ("assistant", "Second message"),
        ("user", "Third message"),
    ];
    copy("TestConversationId", messages, &expected).await;
}

#[tokio::test]
async fn copy_messages_to_workflow_conversation_async() {
    let messages = json!([{"role": "user", "text": "Message to workflow conversation"}]);
    let expected = [("user", "Message to workflow conversation")];
    copy("=System.ConversationId", messages, &expected).await;
}

#[tokio::test]
async fn copy_messages_with_blank_data_value_async() {
    copy("TestConversationId", Json::Null, &[]).await;
}
