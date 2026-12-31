//! The store in memory.

use agent_framework_harness::files::{
    EntryKind, FileEntry, FileError, FileMatch, FileQuery, FileStore, WriteMode,
};

use super::memory;
use crate::stores::{directories, files, found, refused, text, write};

/// Three spellings of one directory. The small form of `İ` has two letters.
const ISTANBUL: [&str; 3] = ["İstanbul", "i\u{307}stanbul", "İSTANBUL/"];

fn is_too_long<T>(result: Result<T, FileError>) -> bool {
    matches!(result, Err(FileError::Io(error)) if error.kind() == std::io::ErrorKind::InvalidFilename)
}

#[tokio::test]
async fn test_in_memory_store_round_trips_files() {
    let store = memory();
    write(&*store, "a.txt", "alpha").await;
    write(&*store, "sub/b.txt", "beta").await;
    assert!(store.has_file("a.txt").await.unwrap());
    assert!(!store.has_file("missing.txt").await.unwrap());
    assert_eq!(text(&*store, "a.txt").await, "alpha");
    assert_eq!(store.read("missing.txt").await.unwrap(), None);
    assert_eq!(files(&*store, "").await, ["a.txt"]);
    assert_eq!(files(&*store, "sub").await, ["b.txt"]);
    assert!(store.delete("a.txt").await.unwrap());
    assert!(!store.delete("a.txt").await.unwrap());
    assert_eq!(files(&*store, "").await.len(), 0);
}

#[tokio::test]
async fn test_in_memory_store_lists_unicode_paths_without_truncation() {
    let store = memory();
    write(&*store, "İstanbul/Notes.md", "memory").await;
    write(&*store, "İstanbul/İzmir/plan.md", "nested memory").await;
    let other = "i\u{307}stanbul/i\u{307}zmir/other.md";
    write(&*store, other, "another memory").await;
    assert_eq!(directories(&*store, "").await, ["İstanbul"]);
    for directory in ISTANBUL {
        assert_eq!(files(&*store, directory).await, ["Notes.md"]);
        assert_eq!(directories(&*store, directory).await, ["İzmir"]);
        let below = format!("{directory}/İzmir");
        assert_eq!(files(&*store, &below).await, ["other.md", "plan.md"]);
        let notes = format!("{directory}/notes.MD");
        assert_eq!(text(&*store, &notes).await, "memory");
    }
}

#[tokio::test]
async fn test_in_memory_store_search_preserves_unicode_relative_paths() {
    let store = memory();
    for path in [
        "İstanbul/Notes.md",
        "İstanbul/İzmir/plan.md",
        "other/notes.md",
    ] {
        write(&*store, path, "memory").await;
    }
    for directory in ISTANBUL {
        let query = FileQuery::new(directory, "memory");
        let direct = found(&*store, query.clone().with_glob("Notes.md")).await;
        assert_eq!(direct, ["Notes.md"]);
        let all = found(&*store, query.recursive()).await;
        assert_eq!(all, ["Notes.md", "İzmir/plan.md"]);
        for name in all {
            let path = format!("{directory}/{name}");
            assert_eq!(text(&*store, &path).await, "memory");
        }
    }
}

#[tokio::test]
async fn test_in_memory_store_search_returns_matches_with_snippets() {
    let store = memory();
    let long = "line one\nThis line has ERROR inside\nline three\r";
    write(&*store, "a.md", long).await;
    write(&*store, "b.md", "no match here").await;
    write(&*store, "notes.txt", "ERROR but wrong extension").await;
    let query = FileQuery::new("", "error");
    let results = store.search(&query.clone().with_glob("*.md")).await;
    let results = results.unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].file_name, "a.md");
    let line = FileMatch {
        line_number: 2,
        line: "This line has ERROR inside\n".to_owned(),
    };
    assert_eq!(results[0].matching_lines, [line]);
    assert!(results[0].snippet.contains("ERROR"));
    assert_eq!(found(&*store, query).await, ["a.md", "notes.txt"]);
}

#[tokio::test]
async fn test_in_memory_store_search_is_recursive_with_root_relative_names() {
    let store = memory();
    write(&*store, "top.md", "ERROR at top").await;
    write(&*store, "reports/q1.md", "ERROR in q1").await;
    write(&*store, "reports/2024/q2.md", "ERROR in q2").await;
    let data = "reports/2024/data.txt";
    write(&*store, data, "ERROR wrong extension").await;

    let query = FileQuery::new("", "error");
    assert_eq!(found(&*store, query.clone()).await, ["top.md"]);
    let query = query.recursive();
    let below = [data, "reports/2024/q2.md", "reports/q1.md"];
    let all = [&below[..], &["top.md"]].concat();
    assert_eq!(found(&*store, query.clone()).await, all);
    // `*` also stands for `/`.
    let scoped = query.clone().with_glob("reports/*");
    assert_eq!(found(&*store, scoped).await, below);
    let markdown = found(&*store, query.with_glob("*.md")).await;
    assert_eq!(markdown, ["reports/2024/q2.md", "reports/q1.md", "top.md"]);
}

#[tokio::test]
async fn test_in_memory_store_search_rejects_invalid_and_oversize_regex() {
    let store = memory();
    write(&*store, "a.md", "hello").await;
    let error = store.search(&FileQuery::new("", "[unclosed")).await;
    assert!(matches!(error, Err(FileError::InvalidPattern(_))));
    let long = store.search(&FileQuery::new("", "a".repeat(257))).await;
    refused(long, "too long");
}

#[tokio::test]
async fn test_in_memory_store_normalizes_paths() {
    let store = memory();
    for bad in ["../escape.txt", "/abs/path.txt", "."] {
        refused(store.write(bad, "boom", WriteMode::Replace).await, bad);
    }
}

#[tokio::test]
async fn test_in_memory_store_rejects_file_ancestor_collision() {
    let store = memory();
    write(&*store, "Reports", "file content").await;
    for path in ["Reports/q1.txt", "reports/deep/q2.txt"] {
        let error = store
            .write(path, "nested content", WriteMode::Replace)
            .await;
        assert!(matches!(error, Err(FileError::ParentIsFile(_))));
    }
    assert_eq!(text(&*store, "Reports").await, "file content");
    let entries = store.list("").await.unwrap();
    assert_eq!(entries, [FileEntry::file("Reports")]);
}

#[tokio::test]
async fn test_in_memory_store_rejects_descendant_directory_collision() {
    let store = memory();
    write(&*store, "Reports/q1.txt", "nested content").await;
    for path in ["Reports", "reports"] {
        let error = store.write(path, "file content", WriteMode::Replace).await;
        assert!(matches!(error, Err(FileError::IsDirectory(_))));
    }
    assert_eq!(text(&*store, "Reports/q1.txt").await, "nested content");
    assert_eq!(store.read("Reports").await.unwrap(), None);
    let entries = store.list("").await.unwrap();
    assert_eq!(entries, [FileEntry::directory("Reports")]);
}

#[tokio::test]
async fn test_in_memory_store_write_file_raises_when_exists_and_no_overwrite() {
    let store = memory();
    write(&*store, "plan.md", "v1").await;
    let error = store.write("plan.md", "v2", WriteMode::CreateNew).await;
    assert!(matches!(error, Err(FileError::AlreadyExists(_))));
    assert_eq!(text(&*store, "plan.md").await, "v1");
    write(&*store, "plan.md", "v3").await;
    assert_eq!(text(&*store, "plan.md").await, "v3");
}

#[tokio::test]
async fn test_in_memory_store_preserves_original_case_on_list_and_search() {
    let store = memory();
    write(&*store, "Plan.MD", "ERROR happens here\n").await;
    write(&*store, "Reports/Q1.MD", "alpha").await;
    assert_eq!(files(&*store, "").await, ["Plan.MD"]);
    assert_eq!(files(&*store, "Reports").await, ["Q1.MD"]);
    assert_eq!(files(&*store, "reports").await, ["Q1.MD"]);
    let query = FileQuery::new("", "error").with_glob("*.MD");
    assert_eq!(found(&*store, query).await, ["Plan.MD"]);
    assert_eq!(text(&*store, "plan.md").await, "ERROR happens here\n");
}

#[tokio::test]
async fn test_in_memory_store_rejects_paths_beyond_the_complexity_bound() {
    let store = memory();
    let deep = format!("{}f", "a/".repeat(8000));
    let long = format!("{}/{}", "b".repeat(3000), "c".repeat(3000));
    for path in [deep, long] {
        let written = store.write(&path, "x", WriteMode::Replace).await;
        assert!(is_too_long(written));
        assert!(is_too_long(store.read(&path).await));
    }
    assert_eq!(store.list("").await.unwrap(), []);
}

/// The store has no index of directories, so there is nothing that could grow with the depth.
#[tokio::test]
async fn test_in_memory_store_accepts_deep_paths_within_the_bound() {
    let store = memory();
    let path = format!("{}f", "d/".repeat(200));
    write(&*store, &path, "x").await;
    assert_eq!(text(&*store, &path).await, "x");
    let entries = store.list(&"d/".repeat(200)).await.unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].kind, EntryKind::File);
}
