//! `RetrieveConversationMessage`.

use serde_json::json;

use crate::support::flow::run;

#[tokio::test]
async fn retrieve_message_successfully_async() {
    let add = |name: &str, content: &str| {
        json!({
            "kind": "AddConversationMessage",
            "conversationId": "TestConversationId",
            "message": format!("Local.{name}"),
            "content": content,
        })
    };
    let get = json!({
        "kind": "RetrieveConversationMessage",
        "conversationId": "TestConversationId",
        "messageId": "=Local.second.message_id",
        "message": "Local.TestMessage",
    });
    let ran = run(json!([add("first", "one"), add("second", "two"), get])).await;
    assert_eq!(ran.get("Local.TestMessage"), ran.get("Local.second"));
    assert_eq!(ran.get("Local.TestMessage.text"), "two");
}
