//! The storage of one conversation keeps the rules of each storage.

use agent_framework_devui::conversation::Conversations;
use agent_framework_workflows::CheckpointStorage;
use serde_json::json;

use super::{checkpoint, session, workflow};

#[tokio::test]
async fn test_checkpoint_storage_protocol() {
    let (all, workflow) = (Conversations::new(), workflow());
    let conversation = session(&all, "session_test_entity_adapter_test");
    let storage: &dyn CheckpointStorage = conversation.checkpoints();
    let checkpoint = checkpoint(&workflow, json!({ "test": "data" }));
    let id = storage.save(&checkpoint).await.unwrap();
    assert_eq!(id, checkpoint.checkpoint_id);
    assert_eq!(storage.load(&id).await.unwrap().checkpoint_id, id);
    let name = workflow.name();
    assert_eq!(storage.list_ids(name).await.unwrap(), [id.as_str()]);
    assert_eq!(storage.list(name).await.unwrap()[0].checkpoint_id, id);
    let latest = storage.latest(name).await.unwrap().unwrap();
    assert_eq!(latest.checkpoint_id, id);
    assert!(storage.delete(&id).await.unwrap());
    assert!(!storage.delete(&id).await.unwrap());
    assert!(storage.load(&id).await.is_err());
}
