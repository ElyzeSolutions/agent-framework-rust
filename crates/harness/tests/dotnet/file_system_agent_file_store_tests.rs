use std::fs;

use agent_framework_harness::files::{
    DiskFileStore, FileMatch, FileQuery, FileSearchResult, FileStore, WriteMode,
};
use tempfile::TempDir;

use crate::stores::{found, link, refused, text, write};

/// A store in the folder `root`. Next to it is the folder `outside`, where a store must never come.
fn disk() -> (TempDir, DiskFileStore) {
    let folder = tempfile::tempdir().unwrap();
    for name in ["root", "outside"] {
        fs::create_dir(folder.path().join(name)).unwrap();
    }
    let store = DiskFileStore::new(folder.path().join("root")).unwrap();
    (folder, store)
}

async fn search(store: &DiskFileStore, pattern: &str) -> Vec<FileSearchResult> {
    store.search(&FileQuery::new("", pattern)).await.unwrap()
}

#[tokio::test]
async fn read_file_async_absolute_path_throws_async() {
    let (_folder, store) = disk();
    refused(store.read("/etc/passwd").await, "Invalid path");
}

#[tokio::test]
async fn delete_file_async_drive_rooted_path_throws_async() {
    let (_folder, store) = disk();
    refused(store.delete("C:\\temp\\file.txt").await, "Invalid path");
}

#[tokio::test]
async fn write_file_async_double_dots_in_file_name_allowed_async() {
    let (_folder, store) = disk();
    write(&store, "notes..md", "content").await;
    assert_eq!(text(&store, "notes..md").await, "content");
}

#[tokio::test]
async fn search_files_async_reports_lines_verbatim_async() {
    let (_folder, store) = disk();
    let content = "Line one\nLine two with match\nLine three\nLine four with match";
    write(&store, "notes.md", content).await;
    let results = search(&store, "match").await;
    assert_eq!(results.len(), 1);
    let line = |line_number, line: &str| FileMatch {
        line_number,
        line: line.to_owned(),
    };
    let expected = [
        line(2, "Line two with match\n"),
        line(4, "Line four with match"),
    ];
    assert_eq!(results[0].matching_lines, expected);
}

/// .NET also ends a line at a lonely `\r`. In Python and Rust it is a letter of the line, so such a text is one line.
#[tokio::test]
async fn search_files_async_end_anchored_pattern_matches_regardless_of_terminator_async() {
    let (_folder, store) = disk();
    for content in [
        "alpha\r\nbeta match\r\ngamma\r\n",
        "alpha\nbeta match\ngamma\n",
    ] {
        write(&store, "notes.md", content).await;
        let results = search(&store, "match$").await;
        assert_eq!(results.len(), 1);
        let lines = &results[0].matching_lines;
        assert_eq!((lines.len(), lines[0].line_number), (1, 2));
    }
}

#[tokio::test]
async fn search_files_async_snippet_is_anchored_at_the_match_async() {
    let (_folder, store) = disk();
    write(&store, "notes.md", &format!("{}\nneedle\n", "x".repeat(60))).await;
    let results = search(&store, "needle").await;
    let expected = format!("{}\nneedle\n", "x".repeat(49));
    assert_eq!(results[0].snippet, expected);
}

#[tokio::test]
async fn search_files_async_non_existent_directory_returns_empty_async() {
    let (_folder, store) = disk();
    let query = FileQuery::new("no-dir", "anything").recursive();
    assert_eq!(store.search(&query).await.unwrap(), []);
}

#[tokio::test]
async fn file_exists_async_symlinked_file_throws_async() {
    let (folder, store) = disk();
    let outside = folder.path().join("outside/target.txt");
    fs::write(&outside, "EXISTS_OUTSIDE").unwrap();
    if link(&outside, &store.root().join("phantom.txt")) {
        refused(store.has_file("phantom.txt").await, "symbolic link");
    }
}

/// A write through a link to nothing would make the file at the end of the link.
#[tokio::test]
async fn write_file_async_dangling_symlink_throws_async() {
    let (folder, store) = disk();
    let missing = folder.path().join("outside/missing.txt");
    if !link(&missing, &store.root().join("dangling.txt")) {
        return;
    }
    for mode in [WriteMode::Replace, WriteMode::CreateNew] {
        let written = store.write("dangling.txt", "CONTENT", mode).await;
        refused(written, "symbolic link");
        assert!(!missing.exists());
    }
}

#[tokio::test]
async fn write_file_async_through_directory_symlink_throws_async() {
    let (folder, store) = disk();
    let outside = folder.path().join("outside");
    if !link(&outside, &store.root().join("linked-output")) {
        return;
    }
    let path = "linked-output/created-by-agent.txt";
    let written = store.write(path, "CONTENT", WriteMode::Replace).await;
    refused(written, "symbolic link");
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
}

#[tokio::test]
async fn create_directory_async_through_directory_symlink_throws_async() {
    let (folder, store) = disk();
    let outside = folder.path().join("outside");
    if !link(&outside, &store.root().join("linked-output")) {
        return;
    }
    let path = "linked-output/created-directory";
    refused(store.create_directory(path).await, "symbolic link");
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
}

#[tokio::test]
async fn search_files_async_root_with_symlinked_file_does_not_leak_content_async() {
    let (folder, store) = disk();
    let outside = folder.path().join("outside/secret.txt");
    fs::write(&outside, "ROOT_LEVEL_SECRET_CONTENT").unwrap();
    if !link(&outside, &store.root().join("env-link.txt")) {
        return;
    }
    write(&store, "normal.txt", "NORMAL_CONTENT").await;
    let names = found(&store, FileQuery::new("", "CONTENT")).await;
    assert_eq!(names, ["normal.txt"]);
}
