//! `RetrieveConversationMessages`.

use serde_json::{Value as Json, json};

use crate::conversations::said;
use crate::support::flow::run;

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
