//! Several tasks remove one file.

use std::fs;

use agent_framework_harness::files::{DiskFileStore, FileStore};

use super::disk;
use crate::stores::write;

/// Two stores remove one file at the same time, many times. Each time only one of them can say that it did it.
async fn only_one_deletes(store: &DiskFileStore, first: &'static str, second: &'static str) {
    let other = DiskFileStore::new(store.root()).unwrap();
    for _ in 0..200 {
        write(store, first, "content").await;
        let (one, two) = (store.clone(), other.clone());
        let one = tokio::spawn(async move { one.delete(first).await.unwrap() });
        let two = tokio::spawn(async move { two.delete(second).await.unwrap() });
        let deleted = (one.await.unwrap(), two.await.unwrap());
        assert!(matches!(deleted, (true, false) | (false, true)));
        assert!(!store.has_file(first).await.unwrap());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn test_filesystem_store_concurrent_delete() {
    let (_folder, store) = disk();
    only_one_deletes(&store, "shared.txt", "shared.txt").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_filesystem_store_concurrent_delete_case_aliases() {
    let (folder, store) = disk();
    write(&store, "Shared.txt", "content").await;
    if !folder.path().join("shared.txt").exists() {
        // On this file system they are two files.
        return;
    }
    only_one_deletes(&store, "Shared.txt", "sHARED.txt").await;
}

/// Python makes the call fail. Here the file goes away before it, and the folder refuses it.
#[tokio::test]
async fn test_filesystem_store_delete_handles_only_missing_file_from_unlink() {
    let (folder, store) = disk();
    write(&store, "gone.txt", "content").await;
    fs::remove_file(folder.path().join("gone.txt")).unwrap();
    assert!(!store.delete("gone.txt").await.unwrap());

    #[cfg(unix)]
    {
        use agent_framework_harness::files::FileError;
        use std::io::ErrorKind;
        use std::os::unix::fs::PermissionsExt;

        write(&store, "closed/denied.txt", "content").await;
        let closed = folder.path().join("closed");
        let set =
            |rights| fs::set_permissions(&closed, fs::Permissions::from_mode(rights)).unwrap();
        set(0o555);
        // The administrator can write to each folder.
        let is_closed = fs::write(closed.join("probe"), "").is_err();
        let deleted = store.delete("closed/denied.txt").await;
        set(0o755);
        if is_closed {
            let Err(FileError::Io(error)) = deleted else {
                panic!("The error is lost: {deleted:?}");
            };
            assert_eq!(error.kind(), ErrorKind::PermissionDenied);
            assert!(closed.join("denied.txt").is_file());
        }
    }
}
