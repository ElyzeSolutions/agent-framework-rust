//! Directories in both stores.

use std::fs;

use agent_framework_harness::files::{
    DiskFileStore, EntryKind, FileEntry, FileError, FileStore, WriteMode,
};

use super::{disk, memory};
use crate::stores::{directories, files, text, write};

/// A list or an error for paths that leave the store.
async fn refuses(store: &dyn FileStore, paths: &[&str]) {
    for path in paths {
        let listed = store.list(path).await;
        assert!(matches!(listed, Err(FileError::Refused(_))), "{path}");
    }
}

async fn is_directory(store: &dyn FileStore, path: &str) -> bool {
    let written = store.write(path, "file", WriteMode::Replace).await;
    matches!(written, Err(FileError::IsDirectory(_)))
}

#[tokio::test]
async fn test_in_memory_store_list_directories() {
    let store = memory();
    for path in [
        "top.md",
        "Reports/q1.md",
        "Reports/2024/q2.md",
        "data/raw.csv",
    ] {
        write(&*store, path, "x").await;
    }
    let mut names = directories(&*store, "").await;
    names.sort_unstable();
    assert_eq!(names, ["Reports", "data"]);
    assert_eq!(directories(&*store, "Reports").await, ["2024"]);
    assert_eq!(directories(&*store, "data").await.len(), 0);
    assert_eq!(directories(&*store, "missing").await.len(), 0);
}

#[tokio::test]
async fn test_in_memory_store_list_directories_rejects_traversal() {
    let store = memory();
    write(&*store, "reports/q1.md", "x").await;
    refuses(&*store, &["../escape", "/abs/path", ".."]).await;
}

#[tokio::test]
async fn test_in_memory_store_create_directory_rejects_existing_file() {
    let store = memory();
    write(&*store, "Reports", "file content").await;
    for path in ["Reports", "reports/nested"] {
        let made = store.create_directory(path).await;
        assert!(matches!(made, Err(FileError::AlreadyExists(_))));
    }
}

#[tokio::test]
async fn test_in_memory_store_explicit_directory_reserves_path_against_write() {
    let store = memory();
    store.create_directory("Reports").await.unwrap();
    assert!(is_directory(&*store, "Reports").await);
    assert!(is_directory(&*store, "reports").await);
    let entries = store.list("").await.unwrap();
    assert_eq!(entries, [FileEntry::directory("Reports")]);
    assert_eq!(store.list("Reports").await.unwrap(), []);
}

#[tokio::test]
async fn test_in_memory_store_explicit_nested_directory_creation() {
    let store = memory();
    store.create_directory("Reports/2026/Q1").await.unwrap();
    for (path, name) in [("", "Reports"), ("Reports", "2026"), ("Reports/2026", "Q1")] {
        let entries = store.list(path).await.unwrap();
        assert_eq!(entries, [FileEntry::directory(name)]);
    }
    assert!(is_directory(&*store, "reports/2026").await);
}

#[tokio::test]
async fn test_in_memory_store_delete_file_cleans_up_implicit_directory_counts() {
    let store = memory();
    write(&*store, "data/temp/file.txt", "file content").await;
    assert!(is_directory(&*store, "data/temp").await);
    assert!(store.delete("data/temp/file.txt").await.unwrap());
    // Nobody made this directory, so it went away with its last file.
    write(&*store, "data/temp", "now a file").await;
    assert_eq!(text(&*store, "data/temp").await, "now a file");
}

#[tokio::test]
async fn test_filesystem_store_list_directories() {
    let (_folder, store) = disk();
    for path in [
        "top.md",
        "reports/q1.md",
        "reports/2024/q2.md",
        "data/raw.csv",
    ] {
        write(&store, path, "x").await;
    }
    assert_eq!(directories(&store, "").await, ["data", "reports"]);
    assert_eq!(directories(&store, "reports").await, ["2024"]);
    assert_eq!(directories(&store, "data").await.len(), 0);
    assert_eq!(directories(&store, "missing").await.len(), 0);
}

#[tokio::test]
async fn test_filesystem_store_list_directories_rejects_traversal() {
    let (_folder, store) = disk();
    write(&store, "reports/q1.md", "x").await;
    refuses(&store, &["../escape", "/etc", "C:/Windows", ".."]).await;
}

#[tokio::test]
async fn test_filesystem_store_create_directory() {
    let (folder, store) = disk();
    store.create_directory("nested/inner").await.unwrap();
    assert!(folder.path().join("nested/inner").is_dir());
}

#[tokio::test]
async fn test_filesystem_store_list_files_accepts_blank_directory() {
    let (_folder, store) = disk();
    write(&store, "a.txt", "alpha").await;
    assert_eq!(files(&store, "").await, ["a.txt"]);
    assert_eq!(files(&store, "   ").await, ["a.txt"]);
}

#[tokio::test]
async fn test_filesystem_delete_is_file_only_and_delete_directory_matches_in_memory() {
    let folder = tempfile::tempdir().unwrap();
    let on_disk = DiskFileStore::new(folder.path().join("root")).unwrap();
    let in_memory = memory();
    let stores: [&dyn FileStore; 2] = [&on_disk, &*in_memory];
    for store in stores {
        store.create_directory("sessions/s1").await.unwrap();
        write(store, "sessions/s1/state.txt", "data").await;
        assert!(!store.delete("sessions/s1").await.unwrap());
        assert!(store.delete("sessions/s1/state.txt").await.unwrap());
        assert_eq!(store.list("sessions/s1").await.unwrap(), []);
        assert!(store.delete_directory("sessions/s1").await.unwrap());
        assert_eq!(store.list("sessions").await.unwrap(), []);
        assert!(!store.delete_directory("sessions/s1").await.unwrap());
        // The root is not a directory that somebody made.
        assert!(!store.delete_directory("").await.unwrap());
        assert!(!store.delete_directory("   ").await.unwrap());
    }
    assert!(fs::metadata(on_disk.root()).unwrap().is_dir());
}

#[tokio::test]
async fn test_in_memory_store_delete_is_file_only() {
    let store = memory();
    store.create_directory("sessions/s1").await.unwrap();
    assert!(!store.delete("sessions/s1").await.unwrap());
    assert!(!store.delete("sessions/s1/state.txt").await.unwrap());
    assert_eq!(directories(&*store, "sessions").await, ["s1"]);

    store.create_directory("sessions/s2").await.unwrap();
    write(&*store, "sessions/s2/state.txt", "data").await;
    assert!(!store.delete("sessions/s2").await.unwrap());
    assert!(store.delete("sessions/s2/state.txt").await.unwrap());
    assert!(!store.delete("sessions/s2").await.unwrap());
    assert!(!store.delete("sessions").await.unwrap());
    let entries = store.list("sessions").await.unwrap();
    assert!(
        entries
            .iter()
            .all(|entry| entry.kind == EntryKind::Directory)
    );
    assert_eq!(directories(&*store, "sessions").await, ["s1", "s2"]);
}

#[tokio::test]
async fn test_in_memory_store_delete_directory_releases_empty_explicit_directory() {
    let store = memory();
    store.create_directory("sessions/s1").await.unwrap();
    assert!(store.delete_directory("sessions/s1").await.unwrap());
    assert_eq!(store.list("sessions").await.unwrap(), []);

    store.create_directory("sessions/s2").await.unwrap();
    write(&*store, "sessions/s2/state.txt", "data").await;
    assert!(!store.delete_directory("sessions/s2").await.unwrap());
    assert!(store.delete("sessions/s2/state.txt").await.unwrap());
    assert!(store.delete_directory("sessions/s2").await.unwrap());
    assert!(store.delete_directory("sessions").await.unwrap());
}
