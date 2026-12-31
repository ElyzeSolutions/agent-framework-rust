use agent_framework_harness::files::{FileQuery, FileStore, MemoryFileStore};

use crate::stores::{files, refused, text, write};

/// The part around the only match in a file with this text.
async fn snippet(content: &str, pattern: &str) -> String {
    let store = MemoryFileStore::new();
    write(&store, "folder/file.md", content).await;
    let results = store.search(&FileQuery::new("folder", pattern)).await;
    let results = results.unwrap();
    assert_eq!(results.len(), 1);
    results[0].snippet.clone()
}

/// A store does not know that some files are the descriptions of others.
#[tokio::test]
async fn list_files_includes_description_files_async() {
    let store = MemoryFileStore::new();
    write(&store, "folder/notes.md", "Content").await;
    write(&store, "folder/notes_description.md", "Desc").await;
    let expected = ["notes.md", "notes_description.md"];
    assert_eq!(files(&store, "folder").await, expected);
}

#[tokio::test]
async fn search_files_returns_matching_line_numbers_async() {
    let store = MemoryFileStore::new();
    let content = "Line one\nLine two with match\nLine three\nLine four with match";
    write(&store, "folder/notes.md", content).await;
    let results = store.search(&FileQuery::new("folder", "match")).await;
    let results = results.unwrap();
    assert_eq!(results.len(), 1);
    let lines = results[0].matching_lines.iter();
    let lines: Vec<_> = lines.map(|line| (line.line_number, &*line.line)).collect();
    let expected = [(2, "Line two with match\n"), (4, "Line four with match")];
    assert_eq!(lines, expected);
}

#[tokio::test]
async fn search_files_snippet_includes_surrounding_context_async() {
    let padding = "A".repeat(60);
    let snippet = snippet(&format!("{padding}MATCH_HERE{padding}"), "MATCH_HERE").await;
    let around = "A".repeat(50);
    assert_eq!(snippet, format!("{around}MATCH_HERE{around}"));
}

#[tokio::test]
async fn search_files_snippet_match_near_start_of_file_async() {
    let snippet = snippet(&format!("MATCH{}", "B".repeat(80)), "MATCH").await;
    assert_eq!(snippet, format!("MATCH{}", "B".repeat(50)));
}

#[tokio::test]
async fn path_normalization_handles_backslashes_and_trailing_slashes_async() {
    let store = MemoryFileStore::new();
    write(&store, "folder\\file.md", "Content").await;
    assert_eq!(text(&store, "folder/file.md").await, "Content");
    assert_eq!(files(&store, "folder/").await, ["file.md"]);
}

#[tokio::test]
async fn read_file_path_traversal_throws_async() {
    let read = MemoryFileStore::new().read("folder/../../escape.md").await;
    refused(read, "Invalid path");
}

#[tokio::test]
async fn write_file_double_dots_in_file_name_allowed_async() {
    let store = MemoryFileStore::new();
    write(&store, "notes..md", "Content").await;
    assert_eq!(text(&store, "notes..md").await, "Content");
}
