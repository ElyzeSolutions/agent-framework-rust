//! Ids of checkpoints that are paths.

use agent_framework_workflows::{
    CheckpointStorage as _, FileCheckpointStorage, WorkflowCheckpoint,
};

fn checkpoint(id: &str) -> WorkflowCheckpoint {
    let mut checkpoint = WorkflowCheckpoint::new("flow", "graph");
    checkpoint.checkpoint_id = id.to_owned();
    checkpoint
}

#[tokio::test]
async fn a_list_has_the_checkpoints_whose_id_is_a_path() {
    let folder = tempfile::tempdir().unwrap();
    let storage = FileCheckpointStorage::new(folder.path()).unwrap();
    storage.save(&checkpoint("batch/one")).await.unwrap();
    let latest = storage.latest("flow").await.unwrap().unwrap();
    assert_eq!(latest.checkpoint_id, "batch/one");

    for id in ["./two", "batch/deep/three", "four"] {
        storage.save(&checkpoint(id)).await.unwrap();
    }
    let mut ids = storage.list_ids("flow").await.unwrap();
    ids.sort();
    assert_eq!(ids, ["./two", "batch/deep/three", "batch/one", "four"]);
    // The place of the file is the one of each earlier version and of Python.
    assert!(folder.path().join("batch").join("one.json").is_file());
    assert!(storage.delete("batch/one").await.unwrap());
    assert_eq!(storage.list_ids("flow").await.unwrap().len(), 3);
}

/// A folder inside belongs to another storage, and a link leads out of the folder.
#[tokio::test]
async fn a_list_has_only_the_checkpoints_of_its_own_storage() {
    let root = tempfile::tempdir().unwrap();
    let storage = FileCheckpointStorage::new(root.path().join("all")).unwrap();
    let inner = FileCheckpointStorage::new(storage.folder().join("inner")).unwrap();
    let outside = FileCheckpointStorage::new(root.path().join("outside")).unwrap();
    inner.save(&checkpoint("one")).await.unwrap();
    outside.save(&checkpoint("link/two")).await.unwrap();
    let target = outside.folder().join("link");
    agent_framework_testkit::symlink(target, storage.folder().join("link")).unwrap();
    assert_eq!(storage.list_ids("flow").await.unwrap(), [""; 0]);
    assert_eq!(inner.list_ids("flow").await.unwrap(), ["one"]);
}
