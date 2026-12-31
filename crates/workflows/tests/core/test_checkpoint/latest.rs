//! Which checkpoint is the newest one.

use agent_framework_workflows::{CheckpointStorage, InMemoryCheckpointStorage, WorkflowCheckpoint};

use super::{empty, storages};
use crate::helpers::TempFolder;

fn at(id: &str, timestamp: &str, previous: Option<&str>) -> WorkflowCheckpoint {
    let mut one = empty("w");
    one.checkpoint_id = id.into();
    one.timestamp = timestamp.into();
    one.previous_checkpoint_id = previous.map(Into::into);
    one
}

async fn latest(storage: &dyn CheckpointStorage, name: &str) -> Option<String> {
    let latest = storage.latest(name).await.unwrap();
    latest.map(|one| one.checkpoint_id)
}

async fn finds_the_newest(storage: &dyn CheckpointStorage) {
    let mut all = Vec::new();
    for name in ["workflow-1", "workflow-1", "workflow-2"] {
        all.push(empty(name));
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    for one in &all {
        storage.save(one).await.unwrap();
    }
    for (name, wanted) in [("workflow-1", 1), ("workflow-2", 2)] {
        let wanted = all[wanted].checkpoint_id.clone();
        assert_eq!(latest(storage, name).await, Some(wanted));
    }
    assert_eq!(latest(storage, "nonexistent-workflow").await, None);
}

#[tokio::test]
async fn test_memory_checkpoint_storage_get_latest() {
    finds_the_newest(&InMemoryCheckpointStorage::new()).await;
}

#[tokio::test]
async fn test_file_checkpoint_storage_get_latest() {
    let folder = TempFolder::new();
    finds_the_newest(&*folder.storage()).await;
}

const NOON: &str = "2026-10-11T12:00:00+00:00";

#[tokio::test]
async fn test_get_latest_resolves_timestamp_ties_through_lineage() {
    let mut order = [
        at("parent", NOON, None),
        at("child", NOON, Some("parent")),
        at("grandchild", NOON, Some("child")),
    ];
    for _ in 0..2 {
        let folder = TempFolder::new();
        for storage in storages(&folder) {
            for one in &order {
                storage.save(one).await.unwrap();
            }
            assert_eq!(latest(&*storage, "w").await.unwrap(), "grandchild");
        }
        order.reverse();
    }
}

#[tokio::test]
async fn test_get_latest_breaks_ties_between_unsuperseded_checkpoints_by_id() {
    for order in [["leaf-a", "leaf-b"], ["leaf-b", "leaf-a"]] {
        let folder = TempFolder::new();
        for storage in storages(&folder) {
            for id in order {
                storage.save(&at(id, NOON, Some("parent"))).await.unwrap();
            }
            assert_eq!(latest(&*storage, "w").await.unwrap(), "leaf-b");
        }
    }
}

#[tokio::test]
async fn test_get_latest_with_mixed_naive_and_aware_timestamps() {
    let folder = TempFolder::new();
    for storage in storages(&folder) {
        let older = at("older-naive", "2026-01-01T00:00:00", None);
        let newer = at("newer-aware", "2026-01-02T00:00:00+00:00", None);
        let newest = at("newest-naive", "2026-01-03T00:00:00", None);
        storage.save(&older).await.unwrap();
        storage.save(&newer).await.unwrap();
        assert_eq!(latest(&*storage, "w").await.unwrap(), "newer-aware");
        storage.save(&newest).await.unwrap();
        assert_eq!(latest(&*storage, "w").await.unwrap(), "newest-naive");
    }
}
