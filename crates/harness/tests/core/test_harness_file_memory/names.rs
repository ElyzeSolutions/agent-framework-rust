//! The names of the files, as a store sees them.

use agent_framework_core::Session;
use agent_framework_harness::FileMemoryProvider;
use agent_framework_harness::files::FileStore;
use serde_json::json;

use super::{list, memory, notes, save};
use crate::stores::{directories, files, shared, write};
use crate::support::{call, turn};

#[tokio::test]
async fn test_description_file_name_replaces_extension() {
    for (name, description) in [
        ("notes.md", "notes_description.md"),
        ("data.json", "data_description.md"),
        ("noext", "noext_description.md"),
        // A name that starts with a dot has no extension.
        (".hidden", ".hidden_description.md"),
    ] {
        let store = memory();
        let turn = notes(shared(&store)).await;
        let file = json!({"file_name": name, "content": "x", "description": "d"});
        call(&turn, "file_memory_write", file).await;
        assert!(
            files(&*store, "session-1")
                .await
                .contains(&description.to_owned())
        );
    }
}

#[tokio::test]
async fn test_is_internal_file_detects_sidecars_and_index() {
    let store = memory();
    let turn = notes(shared(&store)).await;
    for name in [
        "notes_description.md",
        "NOTES_DESCRIPTION.MD",
        "memories.md",
        "Memories.md",
    ] {
        assert!(save(&turn, name, "x").await.contains("reserved"));
        write(&*store, &format!("session-1/{name}"), "x").await;
    }
    assert_eq!(list(&turn).await, json!([]));
    for name in ["notes.md", "description.md"] {
        assert!(save(&turn, name, "x").await.contains("written"));
    }
}

#[tokio::test]
async fn test_combine_paths_joins_with_forward_slash() {
    let store = memory();
    let turn = notes(shared(&store)).await;
    save(&turn, "notes.md", "x").await;
    assert!(store.has_file("session-1/notes.md").await.unwrap());
}

#[tokio::test]
async fn test_tools_reject_nested_paths() {
    let store = memory();
    let turn = notes(shared(&store)).await;
    for name in ["notes/plan.md", "notes\\plan.md"] {
        assert!(save(&turn, name, "x").await.contains("subdirectory"));
    }
    let entries = store.list("").await.unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].name, "session-1");
    assert_eq!(store.list("session-1").await.unwrap(), []);
    let file = json!({"file_name": "notes/plan.md"});
    for tool in ["file_memory_read", "file_memory_delete"] {
        let answer = call(&turn, tool, file.clone()).await;
        assert!(answer.contains("not found"), "{answer}");
    }
}

#[tokio::test]
async fn test_save_rejects_reserved_internal_names() {
    let turn = notes(memory()).await;
    for name in ["memories.md", "notes_description.md"] {
        assert!(save(&turn, name, "x").await.contains("reserved"));
    }
}

#[test]
fn test_safe_session_id_keeps_its_literal_working_folder() {
    let provider = FileMemoryProvider::new(memory());
    assert_eq!(provider.folder("customer-42").unwrap(), "customer-42");
}

#[test]
fn test_multi_segment_scope_becomes_a_single_folder() {
    let folder = |scope| {
        let provider = FileMemoryProvider::new(memory()).with_scope(scope);
        provider.folder("session-1").unwrap()
    };
    assert!(!folder("tenants/alice").contains('/'));
    assert_ne!(folder("tenants/alice"), folder("tenants/bob"));
}

#[test]
fn test_working_folder_is_never_the_store_root() {
    let provider = FileMemoryProvider::new(memory());
    let error = provider.folder("").unwrap_err();
    assert!(error.message().contains("requires a memory scope"));
}

/// A session of Rust always has an id. An empty one becomes a new one, so there is no way to the notes of all sessions.
#[tokio::test]
async fn test_before_run_fails_closed_without_a_scope() {
    let store = memory();
    let provider = FileMemoryProvider::new(shared(&store));
    for number in 1..=2 {
        let turn = turn(&provider, &Session::with_id("")).await;
        save(&turn, "notes.md", "own").await;
        assert_eq!(files(&*store, "").await.len(), 0);
        assert_eq!(directories(&*store, "").await.len(), number);
    }
}
