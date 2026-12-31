//! The store on the disk.

use std::fs;
use std::io::ErrorKind;

use agent_framework_harness::files::{
    DiskFileStore, FileError, FileMatch, FileQuery, FileStore, WriteMode, line_range, split_lines,
};

use super::{disk, memory};
use crate::logs::logs_of;
use crate::stores::{files, found, refused, text, write};

fn kind<T>(result: Result<T, FileError>) -> Option<ErrorKind> {
    match result {
        Err(FileError::Io(error)) => Some(error.kind()),
        _ => None,
    }
}

#[tokio::test]
async fn test_filesystem_store_round_trips_files() {
    let (folder, store) = disk();
    write(&store, "nested/a.txt", "alpha").await;
    let written = fs::read_to_string(folder.path().join("nested/a.txt"));
    assert_eq!(written.unwrap(), "alpha");
    assert_eq!(text(&store, "nested/a.txt").await, "alpha");
    assert_eq!(store.read("missing.txt").await.unwrap(), None);
    assert!(store.has_file("nested/a.txt").await.unwrap());
    assert!(!store.has_file("missing.txt").await.unwrap());
    assert_eq!(files(&store, "nested").await, ["a.txt"]);
    assert_eq!(files(&store, "").await.len(), 0);
    assert!(store.delete("nested/a.txt").await.unwrap());
    assert!(!store.delete("nested/a.txt").await.unwrap());
    assert!(!store.delete("nested").await.unwrap());
    assert!(folder.path().join("nested").is_dir());
}

#[tokio::test]
async fn test_filesystem_store_rejects_traversal_and_rooted_paths() {
    let (_folder, store) = disk();
    for bad in [
        "../escape.txt",
        "/etc/passwd",
        "C:/Windows/System32/notepad.exe",
        ".",
        "..",
    ] {
        refused(store.write(bad, "boom", WriteMode::Replace).await, bad);
    }
}

#[tokio::test]
async fn test_filesystem_store_search_matches_lines_and_filters_globs() {
    let (_folder, store) = disk();
    write(&store, "a.md", "hello\nERROR happens\nbye\r").await;
    write(&store, "b.txt", "ERROR happens too").await;
    write(&store, "c.md", "nothing here").await;
    let query = FileQuery::new("", "error");
    let results = store.search(&query.clone().with_glob("*.md")).await;
    let results = results.unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].file_name, "a.md");
    let line = FileMatch {
        line_number: 2,
        line: "ERROR happens\n".to_owned(),
    };
    assert_eq!(results[0].matching_lines, [line]);
    assert!(results[0].snippet.contains("ERROR"));
    assert_eq!(found(&store, query).await, ["a.md", "b.txt"]);
}

#[tokio::test]
async fn test_filesystem_store_search_reports_crlf_lines_verbatim() {
    let (_folder, store) = disk();
    write(&store, "notes.md", "alpha\r\nbeta match\r\ngamma\r\n").await;
    let results = store.search(&FileQuery::new("", "match")).await.unwrap();
    let line = FileMatch {
        line_number: 2,
        line: "beta match\r\n".to_owned(),
    };
    assert_eq!(results[0].matching_lines, [line]);
}

#[tokio::test]
async fn test_filesystem_store_search_line_numbers_address_the_same_lines_as_the_editor() {
    let (_folder, store) = disk();
    for content in [
        "alpha\r\nbeta match\r\ngamma\r\n",
        "alpha\rbeta match\rgamma",
        "alpha\nbeta match\ngamma\n",
    ] {
        write(&store, "notes.md", content).await;
        let results = store.search(&FileQuery::new("", "match")).await.unwrap();
        let found = &results[0].matching_lines[0];
        let raw = text(&store, "notes.md").await;
        let number = i64::try_from(found.line_number).unwrap();
        assert_eq!(
            line_range(&raw, number, Some(number)).unwrap(),
            [&*found.line]
        );
        let same = split_lines(&raw).nth(found.line_number - 1);
        assert_eq!(same, Some(&*found.line));
    }
}

#[tokio::test]
async fn test_filesystem_store_search_is_recursive_with_root_relative_names() {
    let (_folder, store) = disk();
    write(&store, "top.md", "ERROR at top").await;
    write(&store, "reports/q1.md", "ERROR in q1").await;
    write(&store, "reports/2024/q2.md", "ERROR in q2").await;
    let query = FileQuery::new("", "error");
    assert_eq!(found(&store, query.clone()).await, ["top.md"]);
    let query = query.recursive();
    let below = ["reports/2024/q2.md", "reports/q1.md"];
    let all = [&below[..], &["top.md"]].concat();
    assert_eq!(found(&store, query.clone()).await, all);
    assert_eq!(found(&store, query.with_glob("reports/*")).await, below);
}

#[tokio::test]
async fn test_filesystem_store_search_skips_non_utf8_files() {
    let (folder, store) = disk();
    write(&store, "notes.md", "ERROR happens here").await;
    fs::write(folder.path().join("blob.bin"), [0x80, 0x81, 0x82]).unwrap();
    let query = FileQuery::new("", "error");
    assert_eq!(found(&store, query).await, ["notes.md"]);
}

#[tokio::test]
async fn test_filesystem_store_search_logs_skipped_non_utf8_files() {
    let (folder, store) = disk();
    write(&store, "notes.md", "ERROR happens here").await;
    fs::write(folder.path().join("blob.bin"), [0x80, 0x81, 0x82]).unwrap();
    let search = found(&store, FileQuery::new("", "error"));
    let (names, logs) = logs_of(search).await;
    assert_eq!(names, ["notes.md"]);
    let has = |words: &str| logs.iter().any(|line| line.contains(words));
    assert!(has("WARN Skipping unreadable file during search"));
    assert!(has("skipped 1 unreadable file"));
}

#[tokio::test]
async fn test_filesystem_store_read_file_raises_value_error_on_non_utf8() {
    let (folder, store) = disk();
    fs::write(folder.path().join("blob.bin"), [0x80, 0x81, 0x82]).unwrap();
    refused(store.read("blob.bin").await, "not UTF-8 text");
}

#[test]
fn test_filesystem_store_requires_non_empty_root() {
    refused(DiskFileStore::new(""), "must not be empty");
    refused(DiskFileStore::new("   "), "must not be empty");
}

#[tokio::test]
async fn test_filesystem_store_does_not_create_root_until_write() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("does-not-exist-yet");
    let store = DiskFileStore::new(&root).unwrap();
    assert!(!root.exists());
    assert_eq!(store.read("a.txt").await.unwrap(), None);
    assert!(!store.has_file("a.txt").await.unwrap());
    assert_eq!(store.list("").await.unwrap(), []);
    assert_eq!(found(&store, FileQuery::new("", ".")).await.len(), 0);
    assert!(!root.exists());
    write(&store, "a.txt", "alpha").await;
    assert!(root.is_dir());
    assert_eq!(text(&store, "a.txt").await, "alpha");
}

#[tokio::test]
async fn test_filesystem_store_write_file_raises_when_exists_and_no_overwrite() {
    let (folder, store) = disk();
    let on_disk = || fs::read_to_string(folder.path().join("plan.md")).unwrap();
    write(&store, "plan.md", "v1").await;
    let error = store.write("plan.md", "v2", WriteMode::CreateNew).await;
    assert!(matches!(error, Err(FileError::AlreadyExists(_))));
    assert_eq!(on_disk(), "v1");
    write(&store, "plan.md", "v3").await;
    assert_eq!(on_disk(), "v3");
}

/// Python fails the open call. Here the file and the folder refuse the write themselves.
#[tokio::test]
async fn test_filesystem_store_write_classifies_permission_errors() {
    let (folder, store) = disk();
    fs::create_dir(folder.path().join("target")).unwrap();
    for mode in [WriteMode::CreateNew, WriteMode::Replace] {
        let error = store.write("target", "replace", mode).await;
        assert!(matches!(error, Err(FileError::IsDirectory(_))));
    }
    assert!(folder.path().join("target").is_dir());

    let locked = folder.path().join("locked.txt");
    fs::write(&locked, "keep").unwrap();
    let mut rights = fs::metadata(&locked).unwrap().permissions();
    rights.set_readonly(true);
    fs::set_permissions(&locked, rights).unwrap();
    if fs::OpenOptions::new().write(true).open(&locked).is_ok() {
        // The administrator can write to each file.
        return;
    }
    let written = store.write("locked.txt", "replace", WriteMode::Replace);
    assert_eq!(kind(written.await), Some(ErrorKind::PermissionDenied));
    assert_eq!(fs::read_to_string(&locked).unwrap(), "keep");
}

#[tokio::test]
async fn test_filesystem_store_matches_in_memory_complexity_bound() {
    let (_folder, store) = disk();
    let in_memory = memory();
    let deep = format!("{}f", "a/".repeat(8000));
    let within = format!("{}f", "d/".repeat(200));
    let stores: [&dyn FileStore; 2] = [&store, &*in_memory];
    for store in stores {
        let written = store.write(&deep, "x", WriteMode::Replace).await;
        assert_eq!(kind(written), Some(ErrorKind::InvalidFilename));
        write(store, &within, "x").await;
        assert_eq!(text(store, &within).await, "x");
    }
}

#[tokio::test]
async fn test_filesystem_store_never_rejects_a_path_past_the_windows_limit() {
    let (_folder, store) = disk();
    let path = vec!["d".repeat(40); 8].join("/");
    write(&store, &path, "payload").await;
    assert_eq!(text(&store, &path).await, "payload");
}
