//! Python: `core/tests/workflow/test_checkpoint_storage_conformance.py`.

use agent_framework_core::types::ErrorKind;
use agent_framework_workflows::{DataValue, WorkflowCheckpoint};
use serde_json::json;

use crate::helpers::TempFolder;
use crate::test_checkpoint::{as_json, custom, storages};

fn mutate(one: &mut WorkflowCheckpoint) {
    one.state.insert("key".into(), json!("mutated"));
    one.metadata.insert("test".into(), json!("mutated"));
    let messages = one.messages.get_mut("executor1").unwrap();
    messages[0].data = DataValue::json(json!("mutated"));
    one.pending_request_info_events.clear();
}

fn is_pristine(one: &WorkflowCheckpoint) {
    assert_eq!(as_json(one), as_json(&custom()));
}

#[tokio::test]
async fn test_load_returns_caller_owned_copy() {
    let folder = TempFolder::new();
    for storage in storages(&folder) {
        let id = storage.save(&custom()).await.unwrap();
        mutate(&mut storage.load(&id).await.unwrap());
        is_pristine(&storage.load(&id).await.unwrap());
    }
}

#[tokio::test]
async fn test_repeated_loads_are_independent() {
    let folder = TempFolder::new();
    for storage in storages(&folder) {
        let id = storage.save(&custom()).await.unwrap();
        let mut first = storage.load(&id).await.unwrap();
        let second = storage.load(&id).await.unwrap();
        mutate(&mut first);
        is_pristine(&second);
    }
}

#[tokio::test]
async fn test_get_latest_returns_caller_owned_copy() {
    let folder = TempFolder::new();
    for storage in storages(&folder) {
        storage.save(&custom()).await.unwrap();
        let name = custom().workflow_name;
        mutate(&mut storage.latest(&name).await.unwrap().unwrap());
        is_pristine(&storage.latest(&name).await.unwrap().unwrap());
    }
}

#[tokio::test]
async fn test_list_checkpoints_returns_caller_owned_copies() {
    let folder = TempFolder::new();
    for storage in storages(&folder) {
        storage.save(&custom()).await.unwrap();
        let name = custom().workflow_name;
        let mut listed = storage.list(&name).await.unwrap();
        assert_eq!(listed.len(), 1);
        mutate(&mut listed[0]);
        let again = storage.list(&name).await.unwrap();
        assert_eq!(again.len(), 1);
        is_pristine(&again[0]);
    }
}

#[tokio::test]
async fn test_save_snapshots_at_call_time() {
    let folder = TempFolder::new();
    for storage in storages(&folder) {
        let mut one = custom();
        let id = storage.save(&one).await.unwrap();
        mutate(&mut one);
        is_pristine(&storage.load(&id).await.unwrap());
    }
}

#[tokio::test]
async fn test_list_checkpoints_filters_by_workflow_name() {
    let folder = TempFolder::new();
    for storage in storages(&folder) {
        for name in ["workflow-a", "workflow-b"] {
            let mut one = custom();
            one.workflow_name = name.into();
            one.checkpoint_id = format!("id of {name}");
            storage.save(&one).await.unwrap();
        }
        for name in ["workflow-a", "workflow-b"] {
            let ids = storage.list_ids(name).await.unwrap();
            assert_eq!(ids, [format!("id of {name}")]);
        }
    }
}

#[tokio::test]
async fn test_get_latest_returns_none_when_empty() {
    let folder = TempFolder::new();
    for storage in storages(&folder) {
        let latest = storage.latest("missing-workflow").await.unwrap();
        assert!(latest.is_none());
    }
}

#[tokio::test]
async fn test_load_missing_id_raises() {
    let folder = TempFolder::new();
    for storage in storages(&folder) {
        let error = storage.load("does-not-exist").await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::WorkflowCheckpoint);
    }
}

#[tokio::test]
async fn test_save_returns_id() {
    let folder = TempFolder::new();
    for storage in storages(&folder) {
        let id = storage.save(&custom()).await.unwrap();
        assert_eq!(id, custom().checkpoint_id);
    }
}
