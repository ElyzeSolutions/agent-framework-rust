//! Each conversation has its own checkpoints.

use agent_framework_devui::conversation::{Conversation, Conversations, Order};
use agent_framework_workflows::CheckpointStorage as _;
use serde_json::json;

use super::{checkpoint, session, workflow};

#[tokio::test]
async fn test_conversation_scoped_checkpoint_save() {
    let (all, workflow) = (Conversations::new(), workflow());
    let conversation = session(&all, "conv_test_entity_test123");
    let checkpoint = checkpoint(&workflow, json!({ "test": "data" }));
    let storage = conversation.checkpoints();
    let id = storage.save(&checkpoint).await.unwrap();
    assert_eq!(id, checkpoint.checkpoint_id);
    assert_eq!(storage.list_ids(workflow.name()).await.unwrap(), [id]);
}

#[tokio::test]
async fn test_conversation_isolation() {
    let (all, workflow) = (Conversations::new(), workflow());
    let first = session(&all, "conv_test_entity_aaa");
    let second = session(&all, "conv_test_entity_bbb");
    let checkpoint = checkpoint(&workflow, json!({ "conversation": "A" }));
    first.checkpoints().save(&checkpoint).await.unwrap();
    let count = async |conversation: &Conversation| {
        let list = conversation.checkpoints().list(workflow.name()).await;
        list.unwrap().len()
    };
    assert_eq!(count(&first).await, 1);
    assert_eq!(count(&second).await, 0);
}

#[tokio::test]
async fn test_list_checkpoints_in_session() {
    let (all, workflow) = (Conversations::new(), workflow());
    let conversation = session(&all, "session_test_entity_test456");
    let storage = conversation.checkpoints();
    let mut ids = Vec::new();
    for iteration in 0..3 {
        let checkpoint = checkpoint(&workflow, json!({ "iteration": iteration }));
        ids.push(storage.save(&checkpoint).await.unwrap());
    }
    assert_eq!(storage.list_ids(workflow.name()).await.unwrap(), ids);
}

#[tokio::test]
async fn test_checkpoints_appear_as_conversation_items() {
    let (all, workflow) = (Conversations::new(), workflow());
    let conversation = session(&all, "session_test_entity_items_test");
    for number in 0..2 {
        let mut checkpoint = checkpoint(&workflow, json!({ "iteration": number }));
        checkpoint.checkpoint_id = format!("checkpoint_{number}");
        let storage = conversation.checkpoints();
        storage.save(&checkpoint).await.unwrap();
    }
    let page = conversation.items(100, None, Order::Ascending).await;
    let items = page.unwrap().items;
    assert_eq!(items.len(), 2);
    for (number, item) in items.iter().enumerate() {
        assert_eq!(item["type"], "checkpoint");
        assert_eq!(item["checkpoint_id"], format!("checkpoint_{number}"));
        assert_eq!(item["id"], format!("checkpoint_checkpoint_{number}"));
        assert_eq!(item["workflow_name"], workflow.name());
        assert!(item["timestamp"].is_string());
    }
}

#[tokio::test]
async fn test_load_checkpoint_from_session() {
    let (all, workflow) = (Conversations::new(), workflow());
    let conversation = session(&all, "session_test_entity_test789");
    let state = json!({ "test_key": "test_value" });
    let original = checkpoint(&workflow, state.clone());
    let storage = conversation.checkpoints();
    storage.save(&original).await.unwrap();
    let loaded = storage.load(&original.checkpoint_id).await.unwrap();
    assert_eq!(loaded.checkpoint_id, original.checkpoint_id);
    assert_eq!(loaded.workflow_name, original.workflow_name);
    assert_eq!(serde_json::to_value(loaded.state).unwrap(), state);
}
