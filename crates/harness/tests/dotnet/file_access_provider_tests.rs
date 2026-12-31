use std::sync::Arc;

use agent_framework_core::{Session, Turn};
use agent_framework_harness::FileAccessProvider;
use agent_framework_harness::files::{FileStore, MemoryFileStore};
use serde_json::{Value, json};

use crate::stores::{text, write};
use crate::support::{call, call_json, instructions, messages, turn};

/// A store with these files, and the tools for it.
async fn tools(files: &[(&str, &str)]) -> (Arc<dyn FileStore>, Turn) {
    let store: Arc<dyn FileStore> = Arc::new(MemoryFileStore::new());
    for (name, text) in files {
        write(&*store, name, text).await;
    }
    let provider = FileAccessProvider::new(Arc::clone(&store));
    let turn = turn(&provider, &Session::new()).await;
    (store, turn)
}

/// One field of each entry of an answer.
fn field(answer: &Value, name: &str) -> Vec<String> {
    let entries = answer.as_array().unwrap().iter();
    let mut texts: Vec<_> = entries
        .map(|entry| entry[name].as_str().unwrap().to_owned())
        .collect();
    texts.sort_unstable();
    texts
}

/// The files of a program are not in the context by themselves. The notes of the model are.
#[tokio::test]
async fn provide_ai_context_async_does_not_inject_messages_async() {
    let (_, turn) = tools(&[("notes.md", "Content")]).await;
    assert_eq!(messages(&turn), [""; 0]);
}

/// Only the notes of the model have files with a description.
#[tokio::test]
async fn ls_does_not_filter_description_files_async() {
    let files = [
        ("notes.md", "Content"),
        ("notes_description.md", "Description"),
    ];
    let (_, turn) = tools(&files).await;
    let list = call_json(&turn, "file_access_ls", json!({})).await;
    assert_eq!(field(&list, "name"), ["notes.md", "notes_description.md"]);
}

#[tokio::test]
async fn ls_empty_store_returns_empty_list_async() {
    let (_, turn) = tools(&[]).await;
    let list = call_json(&turn, "file_access_ls", json!({})).await;
    assert_eq!(list, json!([]));
}

#[tokio::test]
async fn ls_with_glob_pattern_filters_entries_async() {
    let (_, turn) = tools(&[("notes.md", "Content"), ("data.txt", "Data")]).await;
    let list = call_json(&turn, "file_access_ls", json!({"glob_pattern": "*.md"})).await;
    assert_eq!(field(&list, "name"), ["notes.md"]);
}

#[tokio::test]
async fn search_files_no_matches_returns_empty_async() {
    let (_, turn) = tools(&[("notes.md", "No matching content here")]).await;
    let pattern = json!({"regex_pattern": "nonexistent pattern xyz"});
    let found = call_json(&turn, "file_access_grep", pattern).await;
    assert_eq!(found, json!([]));
}

#[tokio::test]
async fn search_files_glob_scopes_to_subtree_async() {
    let files = [
        ("root.md", "Important data at root"),
        ("reports/q1.md", "Important data in reports"),
        ("reports/2024/q2.md", "Important data nested deeper"),
    ];
    let (_, turn) = tools(&files).await;
    let query = json!({"regex_pattern": "Important", "glob_pattern": "reports/**"});
    let found = call_json(&turn, "file_access_grep", query).await;
    let expected = ["reports/2024/q2.md", "reports/q1.md"];
    assert_eq!(field(&found, "file_name"), expected);
}

/// Two points in a name lead to no other folder.
#[tokio::test]
async fn save_file_double_dots_in_file_name_allowed_async() {
    let (store, turn) = tools(&[]).await;
    let file = json!({"file_name": "notes..md", "content": "Content"});
    call(&turn, "file_access_write", file).await;
    assert_eq!(text(&*store, "notes..md").await, "Content");
}

#[tokio::test]
async fn options_custom_instructions_overrides_default_async() {
    let provider = FileAccessProvider::new(Arc::new(MemoryFileStore::new()));
    let provider = provider.with_instructions("Custom file access instructions.");
    let turn = turn(&provider, &Session::new()).await;
    assert_eq!(instructions(&turn), "Custom file access instructions.");
}

/// The tool of .NET throws. Here, as in Python, the model reads what is wrong.
#[tokio::test]
async fn replace_lines_out_of_range_throws_async() {
    let (store, turn) = tools(&[("notes.md", "line1\nline2")]).await;
    let edits = json!([{"line_number": 5, "new_line": "X"}]);
    let arguments = json!({"file_name": "notes.md", "edits": edits});
    let answer = call(&turn, "file_access_replace_lines", arguments).await;
    assert!(answer.contains("out of range"), "{answer}");
    assert_eq!(text(&*store, "notes.md").await, "line1\nline2");
}
