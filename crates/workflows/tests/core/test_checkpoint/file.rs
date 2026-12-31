//! The storage in a folder.

use std::fs;

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_workflows::{CheckpointStorage as _, FileCheckpointStorage};

use super::{custom, empty, lists, round_trip, values};
use crate::helpers::TempFolder;

#[tokio::test]
async fn test_file_checkpoint_storage_save_and_load() {
    let folder = TempFolder::new();
    round_trip(&*folder.storage(), &custom()).await;
    assert!(folder.0.join("test-checkpoint-123.json").exists());
}

fn is_refused(error: &Error) {
    assert_eq!(error.kind(), ErrorKind::WorkflowCheckpoint);
    assert!(error.message().contains("Invalid checkpoint ID"), "{error}");
}

#[tokio::test]
async fn test_file_checkpoint_storage_rejects_anchored_windows_ids_before_resolving() {
    let folder = TempFolder::new();
    let storage = folder.storage();
    let mut ids = vec![
        r"\\example.invalid\share",
        r"\\example.invalid\share\",
        r"\\example.invalid\share\checkpoint",
        r"\\example.invalid@SSL\DavWWWRoot\checkpoint",
        r"\\?\UNC\example.invalid\share\checkpoint",
        r"C:\checkpoints\checkpoint",
        r"\checkpoints\checkpoint",
        "/checkpoints/checkpoint",
    ];
    if cfg!(windows) {
        // On another system this is a usual file name.
        ids.push("C:checkpoint");
    }
    for id in ids {
        let mut one = empty("test-workflow");
        one.checkpoint_id = id.into();
        is_refused(&storage.save(&one).await.unwrap_err());
        is_refused(&storage.load(id).await.unwrap_err());
        is_refused(&storage.delete(id).await.unwrap_err());
    }
}

#[tokio::test]
async fn test_file_checkpoint_storage_rejects_absolute_id_inside_storage_before_resolving() {
    let folder = TempFolder::new();
    let id = folder.0.join("checkpoint");
    let result = folder.storage().load(id.to_str().unwrap()).await;
    is_refused(&result.unwrap_err());
}

async fn accepts(id: &str) {
    let folder = TempFolder::new();
    let storage = folder.storage();
    let mut one = empty("test-workflow");
    one.checkpoint_id = id.into();
    round_trip(&*storage, &one).await;
    assert!(storage.delete(id).await.unwrap());
}

#[tokio::test]
async fn test_file_checkpoint_storage_preserves_relative_ids() {
    accepts("checkpoint-123").await;
    accepts("./Round-A").await;
}

#[cfg(unix)]
#[tokio::test]
async fn test_file_checkpoint_storage_preserves_posix_literal_ids() {
    accepts(r"part\name").await;
    accepts("C:checkpoint").await;
}

#[tokio::test]
async fn test_file_checkpoint_storage_rejects_relative_path_outside_storage() {
    let folder = TempFolder::new();
    let storage = FileCheckpointStorage::new(folder.0.join("checkpoints")).unwrap();
    is_refused(&storage.load("../outside").await.unwrap_err());
}

#[cfg(unix)]
#[tokio::test]
async fn test_file_checkpoint_storage_rejects_symlink_outside_storage() {
    let folder = TempFolder::new();
    let storage = FileCheckpointStorage::new(folder.0.join("checkpoints")).unwrap();
    let target = folder.0.join("outside.json");
    fs::write(&target, "").unwrap();
    std::os::unix::fs::symlink(&target, storage.folder().join("link.json")).unwrap();
    is_refused(&storage.load("link").await.unwrap_err());
}

#[tokio::test]
async fn test_file_checkpoint_storage_load_nonexistent() {
    let folder = TempFolder::new();
    let error = folder.storage().load("nonexistent-id").await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::WorkflowCheckpoint);
}

#[tokio::test]
async fn test_file_checkpoint_storage_list() {
    let folder = TempFolder::new();
    lists(&*folder.storage()).await;
}

#[tokio::test]
async fn test_file_checkpoint_storage_delete() {
    let folder = TempFolder::new();
    let storage = folder.storage();
    let one = empty("test-workflow");
    storage.save(&one).await.unwrap();
    let path = folder.0.join(format!("{}.json", one.checkpoint_id));
    assert!(path.exists());
    assert!(storage.delete(&one.checkpoint_id).await.unwrap());
    assert!(!path.exists());
    assert!(!storage.delete(&one.checkpoint_id).await.unwrap());
}

#[tokio::test]
async fn test_file_checkpoint_storage_directory_creation() {
    let folder = TempFolder::new();
    let nested = folder.0.join("nested").join("checkpoint").join("storage");
    let storage = FileCheckpointStorage::new(&nested).unwrap();
    assert!(nested.is_dir());
    let one = empty("test-workflow");
    storage.save(&one).await.unwrap();
    assert!(nested.join(format!("{}.json", one.checkpoint_id)).exists());
}

#[tokio::test]
async fn test_file_checkpoint_storage_corrupted_file() {
    let folder = TempFolder::new();
    fs::write(folder.0.join("corrupted.json"), "{ invalid json }").unwrap();
    let all = folder.storage().list("any-workflow").await.unwrap();
    assert_eq!(all.len(), 0);
}

/// The text of the error for a file with these bytes.
async fn load_error(bytes: &[u8]) -> String {
    let folder = TempFolder::new();
    fs::write(folder.0.join("bad.json"), bytes).unwrap();
    let error = folder.storage().load("bad").await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::WorkflowCheckpoint);
    error.message().to_owned()
}

#[tokio::test]
async fn test_file_checkpoint_storage_load_invalid_json_raises() {
    let text = load_error(b"{ not json").await;
    assert!(text.contains("not valid JSON"), "{text}");
}

#[tokio::test]
async fn test_file_checkpoint_storage_load_invalid_utf8_raises() {
    let text = load_error(b"{\"x\": \"\xff\xfe\"}").await;
    assert!(text.contains("not valid UTF-8"), "{text}");
}

#[tokio::test]
async fn test_file_checkpoint_storage_list_ids_matches_list_decode_filter() {
    let folder = TempFolder::new();
    let storage = folder.storage();
    let good = empty("wf-a");
    storage.save(&good).await.unwrap();
    // The JSON is right, but it is no checkpoint.
    let bad = r#"{ "workflow_name": "wf-a", "checkpoint_id": "orphan-blocked" }"#;
    fs::write(folder.0.join("orphan-blocked.json"), bad).unwrap();
    let ids = storage.list_ids("wf-a").await.unwrap();
    assert_eq!(ids, [good.checkpoint_id]);
    assert_eq!(storage.list("wf-a").await.unwrap().len(), 1);
}

#[tokio::test]
async fn test_file_checkpoint_storage_json_serialization() {
    let folder = TempFolder::new();
    folder.storage().save(&custom()).await.unwrap();
    // Another program can read the file without this crate.
    let text = fs::read_to_string(folder.0.join("test-checkpoint-123.json")).unwrap();
    let data: serde_json::Value = serde_json::from_str(&text).unwrap();
    let message = &data["messages"]["executor1"][0]["data"]["value"];
    assert_eq!(message["nested"]["value"], 42);
    assert_eq!(data["state"]["list"], serde_json::json!([1, 2, 3]));
    assert_eq!(data["state"]["bool"], true);
    assert!(data["state"]["null"].is_null());
    let request = &data["pending_request_info_events"]["req123"];
    assert_eq!(request["data"]["value"], "test");
}

#[tokio::test]
async fn test_file_checkpoint_storage_list_ids_corrupted_file() {
    let folder = TempFolder::new();
    let storage = folder.storage();
    let one = empty("test-workflow");
    storage.save(&one).await.unwrap();
    fs::write(folder.0.join("corrupted.json"), "{ invalid json }").unwrap();
    let ids = storage.list_ids("test-workflow").await.unwrap();
    assert_eq!(ids, [one.checkpoint_id]);
}

#[tokio::test]
async fn test_file_checkpoint_storage_list_ids_empty() {
    let folder = TempFolder::new();
    let ids = folder.storage().list_ids("any-workflow").await.unwrap();
    assert_eq!(ids.len(), 0);
}

#[tokio::test]
async fn test_file_checkpoint_storage_roundtrip_json_native_types() {
    values::native_types(&*TempFolder::new().storage()).await;
}

#[tokio::test]
async fn test_file_checkpoint_storage_roundtrip_datetime() {
    values::times(&*TempFolder::new().storage()).await;
}

#[tokio::test]
async fn test_file_checkpoint_storage_roundtrip_dataclass() {
    values::structs(&*TempFolder::new().storage()).await;
}

#[tokio::test]
async fn test_file_checkpoint_storage_roundtrip_tuple_and_set() {
    values::tuples_and_sets(&*TempFolder::new().storage()).await;
}

#[tokio::test]
async fn test_file_checkpoint_storage_roundtrip_complex_nested_structures() {
    values::nested(&*TempFolder::new().storage()).await;
}

#[tokio::test]
async fn test_file_checkpoint_storage_roundtrip_messages_with_complex_data() {
    values::messages(&*TempFolder::new().storage()).await;
}

#[tokio::test]
async fn test_file_checkpoint_storage_roundtrip_pending_request_info_events() {
    values::requests(&*TempFolder::new().storage()).await;
}

#[tokio::test]
async fn test_file_checkpoint_storage_roundtrip_full_checkpoint() {
    values::full(&*TempFolder::new().storage()).await;
}

#[tokio::test]
async fn test_file_checkpoint_storage_roundtrip_bytes() {
    values::bytes(&*TempFolder::new().storage()).await;
}

#[tokio::test]
async fn test_file_checkpoint_storage_roundtrip_empty_collections() {
    values::empties(&*TempFolder::new().storage()).await;
}
