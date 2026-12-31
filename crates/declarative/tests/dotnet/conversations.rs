//! Conversations of a workflow: make one, add, copy and read messages.

use std::collections::BTreeSet;

use serde_json::{Value as Json, json};

use crate::support::flow::{Ran, after, run};

/// The ids of all conversations next to the one of the workflow.
fn made(ran: &Ran) -> BTreeSet<String> {
    let own = ran
        .get("System.ConversationId")
        .as_str()
        .unwrap()
        .to_owned();
    let all = ran.get("System.conversations").as_object().unwrap().keys();
    all.filter(|id| **id != own).cloned().collect()
}

/// Role and text of the messages.
fn said(messages: &Json) -> Vec<(&str, &str)> {
    let messages = messages.as_array().unwrap().iter();
    messages
        .map(|one| (one["role"].as_str().unwrap(), one["text"].as_str().unwrap()))
        .collect()
}

mod create_conversation_executor_test {
    use super::*;

    async fn create(count: usize) {
        let one =
            json!({"kind": "CreateConversation", "conversationId": "Local.TestConversationId"});
        let ran = run(vec![one; count].into()).await;
        let all = made(&ran);
        assert_eq!(all.len(), count);
        assert!(all.contains(ran.get("Local.TestConversationId").as_str().unwrap()));
    }

    #[tokio::test]
    async fn create_new_conversation_async() {
        create(1).await;
    }

    #[tokio::test]
    async fn create_multiple_conversations_async() {
        create(4).await;
    }
}

mod add_conversation_message_executor_test {
    use super::*;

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
}

mod copy_conversation_messages_executor_test {
    use super::*;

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
}

mod retrieve_conversation_messages_executor_test {
    use super::*;

    /// Reads messages of a conversation with the texts 1 to 5.
    async fn retrieve(fields: Json) -> Vec<String> {
        let add = |number: i32| {
            json!({
                "kind": "AddConversationMessage",
                "conversationId": "TestConversationId",
                "message": format!("Local.m{number}"),
                "content": number.to_string(),
            })
        };
        let mut get = json!({
            "kind": "RetrieveConversationMessages",
            "conversationId": "TestConversationId",
            "messages": "Local.TestMessages",
        });
        let all = get.as_object_mut().unwrap();
        all.extend(fields.as_object().unwrap().clone());
        let ran = run(json!([add(1), add(2), add(3), add(4), add(5), get])).await;
        let messages = said(ran.get("Local.TestMessages")).into_iter();
        messages.map(|(_, text)| text.to_owned()).collect()
    }

    #[tokio::test]
    async fn retrieve_all_messages_successfully_async() {
        assert_eq!(retrieve(json!({})).await, ["1", "2", "3", "4", "5"]);
    }

    #[tokio::test]
    async fn retrieve_messages_with_optional_values_async() {
        let after = "=Local.m1.message_id";
        let before = "=Local.m5.message_id";
        let fields = json!({"limit": 2, "messageAfter": after, "messageBefore": before});
        assert_eq!(retrieve(fields).await, ["2", "3"]);
        let newest = json!({
            "limit": 2,
            "messageAfter": after,
            "messageBefore": before,
            "sortOrder": "NewestFirst",
        });
        assert_eq!(retrieve(newest).await, ["4", "3"]);
    }
}
