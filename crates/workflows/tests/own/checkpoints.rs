//! Which checkpoint is the newest one, and when a file is safe.

use agent_framework_workflows::{WorkflowCheckpoint, latest_checkpoint};

fn at(id: &str, timestamp: &str) -> WorkflowCheckpoint {
    let mut one = WorkflowCheckpoint::new("w", "graph");
    one.checkpoint_id = id.into();
    one.timestamp = timestamp.into();
    one
}

fn newest<const N: usize>(all: [(&str, &str); N]) -> String {
    let all = all.map(|(id, time)| at(id, time)).into();
    latest_checkpoint(all).unwrap().checkpoint_id
}

/// Python stops with an error at a date that is not in the calendar. Here it is older than each real one.
#[test]
fn a_time_that_does_not_exist_is_never_the_newest_one() {
    for wrong in [
        "2027-02-30T00:00:00Z",
        "2027-02-29T00:00:00Z",
        "2027-13-01T00:00:00Z",
        "2027-04-31T00:00:00Z",
        "2027-03-01T24:00:01Z",
        "2027-03-01T00:60:00Z",
        "2027-03-01T00:00:61Z",
        "2027-03-01T00:00:00-24:00",
        "2027-03-01T00:00:00-01:60",
        "2027-+4-01T00:00:00Z",
        "99999-01-01T00:00:00Z",
    ] {
        let found = newest([("z", wrong), ("good", "2027-01-01T00:00:00Z")]);
        assert_eq!(found, "good", "{wrong}");
    }
    let found = newest([
        ("leap", "2028-02-29T23:59:59.9+00:00"),
        ("before", "2028-02-29T23:59:59+00:00"),
        ("zone", "2028-03-01T01:59:59+02:00"),
    ]);
    assert_eq!(found, "leap");
}

/// Nobody can open this folder to bring the new name to the disk. So a save must not say that the file is safe.
#[cfg(unix)]
#[tokio::test]
async fn a_checkpoint_is_not_saved_when_its_name_is_perhaps_not_on_the_disk() {
    use std::os::unix::fs::PermissionsExt as _;

    use agent_framework_workflows::{CheckpointStorage as _, FileCheckpointStorage};

    let folder = std::env::temp_dir().join(format!("checkpoints-{}", uuid::Uuid::new_v4()));
    let storage = FileCheckpointStorage::new(&folder).unwrap();
    let allow = |mode| {
        let mode = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(&folder, mode).unwrap();
    };
    let one = at("one", "2027-01-01T00:00:00Z");
    allow(0o300);
    let is_root = std::fs::File::open(&folder).is_ok();
    let end = storage.save(&one).await;
    allow(0o700);
    if !is_root {
        let error = end.unwrap_err();
        assert!(
            error.message().contains("perhaps not on the disk"),
            "{error}"
        );
    }
    // The same save again is enough.
    assert_eq!(storage.save(&one).await.unwrap(), "one");
    assert_eq!(storage.list("w").await.unwrap().len(), 1);
    std::fs::remove_dir_all(&folder).unwrap();
}
