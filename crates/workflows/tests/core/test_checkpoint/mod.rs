//! Python: `core/tests/workflow/test_checkpoint.py`.

mod file;
mod latest;
mod memory;
mod queue;
mod resume;
pub mod values;

use std::sync::Arc;

use agent_framework_workflows::{CheckpointStorage, InMemoryCheckpointStorage, WorkflowCheckpoint};
use serde_json::{Value, json};

use crate::helpers::TempFolder;

pub fn empty(workflow_name: &str) -> WorkflowCheckpoint {
    WorkflowCheckpoint::new(workflow_name, "test-hash")
}

/// The storages of the crate.
pub fn storages(folder: &TempFolder) -> [Arc<dyn CheckpointStorage>; 2] {
    [Arc::new(InMemoryCheckpointStorage::new()), folder.storage()]
}

/// A checkpoint as data, to compare two of them.
pub fn as_json(checkpoint: &WorkflowCheckpoint) -> Value {
    serde_json::to_value(checkpoint).unwrap()
}

/// Saves and loads.
pub async fn round_trip(
    storage: &dyn CheckpointStorage,
    checkpoint: &WorkflowCheckpoint,
) -> WorkflowCheckpoint {
    let id = storage.save(checkpoint).await.unwrap();
    assert_eq!(id, checkpoint.checkpoint_id);
    let loaded = storage.load(&id).await.unwrap();
    assert_eq!(as_json(&loaded), as_json(checkpoint));
    loaded
}

/// A checkpoint with something in each field.
pub fn custom() -> WorkflowCheckpoint {
    let json = json!({
        "checkpoint_id": "test-checkpoint-123",
        "workflow_name": "test-workflow-456",
        "graph_signature_hash": "test-hash-456",
        "previous_checkpoint_id": null,
        "timestamp": "2026-10-11T12:00:00+00:00",
        "messages": { "executor1": [{
            "data": { "type": "any", "value": { "nested": { "value": 42 } } },
            "source_id": "executor1",
        }] },
        "state": { "key": "value", "list": [1, 2, 3], "bool": true, "null": null },
        "pending_request_info_events": { "req123": {
            "request_id": "req123",
            "source_executor_id": "executor1",
            "data": { "type": "string", "value": "test" },
            "response_type": "boolean",
        } },
        "iteration_count": 5,
        "metadata": { "test": true },
        "version": "2.0",
    });
    serde_json::from_value(json).unwrap()
}

#[test]
fn test_workflow_checkpoint_default_values() {
    let one = empty("test-workflow");
    assert_ne!(one.checkpoint_id, "");
    assert_eq!(one.workflow_name, "test-workflow");
    assert_eq!(one.graph_signature_hash, "test-hash");
    assert_ne!(one.timestamp, "");
    let json = as_json(&one);
    for name in [
        "messages",
        "state",
        "pending_request_info_events",
        "metadata",
    ] {
        assert_eq!(json[name], json!({}), "{name}");
    }
    assert_eq!(one.previous_checkpoint_id, None);
    assert_eq!(one.iteration_count, 0);
    assert_eq!(one.version, "1.0");
}

#[test]
fn test_workflow_checkpoint_custom_values() {
    let one = custom();
    assert_eq!(one.checkpoint_id, "test-checkpoint-123");
    assert_eq!(one.workflow_name, "test-workflow-456");
    assert_eq!(one.graph_signature_hash, "test-hash-456");
    assert_eq!(one.timestamp, "2026-10-11T12:00:00+00:00");
    assert_eq!(one.messages["executor1"].len(), 1);
    assert_eq!(one.state["key"], "value");
    let request = &one.pending_request_info_events["req123"];
    assert_eq!(request.data.get::<String>().as_deref(), Some("test"));
    assert_eq!(one.iteration_count, 5);
    assert_eq!(one.metadata["test"], true);
    assert_eq!(one.version, "2.0");
}

#[test]
fn test_workflow_checkpoint_to_dict() {
    let json = as_json(&custom());
    assert_eq!(json["checkpoint_id"], "test-checkpoint-123");
    assert_eq!(json["workflow_name"], "test-workflow-456");
    assert_eq!(json["graph_signature_hash"], "test-hash-456");
    let data = &json["messages"]["executor1"][0]["data"]["value"];
    assert_eq!(data["nested"]["value"], 42);
    assert_eq!(json["state"]["key"], "value");
    assert_eq!(json["iteration_count"], 5);
}

#[test]
fn test_workflow_checkpoint_previous_checkpoint_id() {
    let mut one = empty("test-workflow");
    one.previous_checkpoint_id = Some("previous-id-123".into());
    assert_eq!(as_json(&one)["previous_checkpoint_id"], "previous-id-123");
}

#[tokio::test]
async fn test_checkpoint_storage_protocol_compliance() {
    let folder = TempFolder::new();
    for storage in storages(&folder) {
        let one = empty("w");
        let id = round_trip(&*storage, &one).await.checkpoint_id;
        assert_eq!(storage.list("w").await.unwrap().len(), 1);
        assert_eq!(
            storage.list_ids("w").await.unwrap(),
            std::slice::from_ref(&id)
        );
        assert!(storage.latest("w").await.unwrap().is_some());
        assert!(storage.delete(&id).await.unwrap());
    }
}

/// Lists and deletes, the same for each storage.
async fn lists(storage: &dyn CheckpointStorage) {
    let (one, two, three) = (
        empty("workflow-1"),
        empty("workflow-1"),
        empty("workflow-2"),
    );
    for checkpoint in [&one, &two, &three] {
        storage.save(checkpoint).await.unwrap();
    }
    let mut wanted = [one.checkpoint_id, two.checkpoint_id];
    wanted.sort();
    for (name, wanted) in [
        ("workflow-1", &wanted[..]),
        ("workflow-2", &[three.checkpoint_id]),
        ("nonexistent-workflow", &[]),
    ] {
        let mut ids = storage.list_ids(name).await.unwrap();
        ids.sort();
        assert_eq!(ids, wanted);
        let all = storage.list(name).await.unwrap();
        let mut ids: Vec<String> = all.into_iter().map(|one| one.checkpoint_id).collect();
        ids.sort();
        assert_eq!(ids, wanted);
    }
}
