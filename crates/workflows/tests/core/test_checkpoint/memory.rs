//! The storage in memory.

use agent_framework_core::types::ErrorKind;
use agent_framework_workflows::{CheckpointStorage as _, InMemoryCheckpointStorage};

use super::{custom, empty, lists, round_trip, values};

#[tokio::test]
async fn test_memory_checkpoint_storage_save_and_load() {
    round_trip(&InMemoryCheckpointStorage::new(), &custom()).await;
}

#[tokio::test]
async fn test_memory_checkpoint_storage_load_nonexistent() {
    let storage = InMemoryCheckpointStorage::new();
    let error = storage.load("nonexistent-id").await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::WorkflowCheckpoint);
}

#[tokio::test]
async fn test_memory_checkpoint_storage_list() {
    lists(&InMemoryCheckpointStorage::new()).await;
}

#[tokio::test]
async fn test_memory_checkpoint_storage_delete() {
    let storage = InMemoryCheckpointStorage::new();
    let one = empty("test-workflow");
    storage.save(&one).await.unwrap();
    assert!(storage.delete(&one.checkpoint_id).await.unwrap());
    storage.load(&one.checkpoint_id).await.unwrap_err();
    assert!(!storage.delete(&one.checkpoint_id).await.unwrap());
}

#[tokio::test]
async fn test_memory_checkpoint_storage_roundtrip_json_native_types() {
    values::native_types(&InMemoryCheckpointStorage::new()).await;
}

#[tokio::test]
async fn test_memory_checkpoint_storage_roundtrip_datetime() {
    values::times(&InMemoryCheckpointStorage::new()).await;
}

#[tokio::test]
async fn test_memory_checkpoint_storage_roundtrip_dataclass() {
    values::structs(&InMemoryCheckpointStorage::new()).await;
}

#[tokio::test]
async fn test_memory_checkpoint_storage_roundtrip_tuple_and_set() {
    values::tuples_and_sets(&InMemoryCheckpointStorage::new()).await;
}

#[tokio::test]
async fn test_memory_checkpoint_storage_roundtrip_complex_nested_structures() {
    values::nested(&InMemoryCheckpointStorage::new()).await;
}

#[tokio::test]
async fn test_memory_checkpoint_storage_roundtrip_messages_with_complex_data() {
    values::messages(&InMemoryCheckpointStorage::new()).await;
}

#[tokio::test]
async fn test_memory_checkpoint_storage_roundtrip_pending_request_info_events() {
    values::requests(&InMemoryCheckpointStorage::new()).await;
}

#[tokio::test]
async fn test_memory_checkpoint_storage_roundtrip_full_checkpoint() {
    values::full(&InMemoryCheckpointStorage::new()).await;
}

#[tokio::test]
async fn test_memory_checkpoint_storage_roundtrip_bytes() {
    values::bytes(&InMemoryCheckpointStorage::new()).await;
}

#[tokio::test]
async fn test_memory_checkpoint_storage_roundtrip_empty_collections() {
    values::empties(&InMemoryCheckpointStorage::new()).await;
}
