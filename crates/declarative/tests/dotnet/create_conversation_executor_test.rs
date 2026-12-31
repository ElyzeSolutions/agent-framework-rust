//! `CreateConversation`.

use serde_json::json;

use crate::conversations::made;
use crate::support::flow::run;

async fn create(count: usize) {
    let one = json!({"kind": "CreateConversation", "conversationId": "Local.TestConversationId"});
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
