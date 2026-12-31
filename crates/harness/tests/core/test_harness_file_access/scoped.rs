//! Files that belong to one session or scope.

use std::collections::BTreeSet;
use std::sync::Arc;

use agent_framework_agent::files::safe_name;
use agent_framework_core::{Session, Turn};
use agent_framework_harness::files::MemoryFileStore;
use agent_framework_harness::{FileAccessProvider, FileMemoryProvider};
use serde_json::json;

use super::memory;
use crate::identifiers::COLLIDING;
use crate::stores::{directories, files, shared};
use crate::support::{call, call_json, turn};

async fn scoped(store: &Arc<MemoryFileStore>, session: &str) -> Turn {
    let provider = FileAccessProvider::new(shared(store)).session_scoped();
    turn(&provider, &Session::with_id(session)).await
}

async fn save(turn: &Turn, name: &str, content: &str) {
    let file = json!({"file_name": name, "content": content});
    let answer = call(turn, "file_access_write", file).await;
    assert!(answer.contains("written"), "{answer}");
}

async fn read(turn: &Turn, name: &str) -> String {
    call(turn, "file_access_read", json!({"file_name": name})).await
}

#[tokio::test]
async fn test_session_scoped_provider_isolates_sessions() {
    let store = memory();
    let one = scoped(&store, "session-a").await;
    let two = scoped(&store, "session-b").await;
    save(&one, "notes.txt", "AAA").await;
    save(&two, "notes.txt", "BBB").await;
    assert_eq!(directories(&*store, "").await, ["~access-"]);
    let folders = directories(&*store, "~access-").await;
    assert_eq!(folders, ["session-a", "session-b"]);
    assert_eq!(files(&*store, "").await.len(), 0);
    assert_eq!(read(&one, "notes.txt").await, "AAA");
    assert_eq!(read(&two, "notes.txt").await, "BBB");
}

#[tokio::test]
async fn test_session_scoped_provider_isolates_colliding_session_ids() {
    for other in &COLLIDING[1..] {
        let store = memory();
        let one = scoped(&store, COLLIDING[0]).await;
        let two = scoped(&store, other).await;
        save(&one, "f.txt", "BASE").await;
        save(&two, "f.txt", "OTHER").await;
        assert_eq!(directories(&*store, "").await, ["~access-"]);
        assert_eq!(directories(&*store, "~access-").await.len(), 2);
        assert_eq!(read(&one, "f.txt").await, "BASE");
        assert_eq!(read(&two, "f.txt").await, "OTHER");
    }
}

/// A session of Rust always has an id. An empty one becomes a new one, so there is no way to the files of all sessions.
#[tokio::test]
async fn test_session_scoped_provider_fails_closed_without_session_or_scope() {
    let store = memory();
    for number in 1..=2 {
        let turn = scoped(&store, "").await;
        save(&turn, "notes.txt", "own").await;
        assert_eq!(files(&*store, "").await.len(), 0);
        assert_eq!(directories(&*store, "~access-").await.len(), number);
    }
}

#[tokio::test]
async fn test_session_scoped_provider_scope_overrides_session() {
    let store = memory();
    let provider = FileAccessProvider::new(shared(&store)).session_scoped();
    let provider = provider.with_scope("tenant-1");
    let one = turn(&provider, &Session::with_id("session-a")).await;
    let two = turn(&provider, &Session::with_id("session-b")).await;
    save(&one, "shared.md", "SHARED").await;
    assert_eq!(read(&two, "shared.md").await, "SHARED");
    assert_eq!(directories(&*store, "").await, ["~access-"]);
    assert_eq!(directories(&*store, "~access-").await, ["tenant-1"]);
}

#[tokio::test]
async fn test_session_scoped_provider_grep_returns_session_relative_names() {
    let turn = scoped(&memory(), "session-a").await;
    save(&turn, "docs/notes.txt", "hello world").await;
    let pattern = json!({"regex_pattern": "hello"});
    let results = call_json(&turn, "file_access_grep", pattern).await;
    assert_eq!(results[0]["file_name"], "docs/notes.txt");
}

#[tokio::test]
async fn test_session_scoped_disabled_keeps_shared_store_semantics() {
    let store = memory();
    let provider = FileAccessProvider::new(shared(&store));
    let one = turn(&provider, &Session::with_id("session-a")).await;
    let two = turn(&provider, &Session::with_id("session-b")).await;
    save(&one, "notes.txt", "AAA").await;
    let file = json!({"file_name": "notes.txt", "content": "BBB", "overwrite": true});
    call(&two, "file_access_write", file).await;
    assert_eq!(directories(&*store, "").await.len(), 0);
    assert_eq!(files(&*store, "").await, ["notes.txt"]);
    assert_eq!(read(&two, "notes.txt").await, "BBB");
}

#[tokio::test]
async fn test_session_scoped_provider_uses_file_access_namespace_prefix() {
    let store = memory();
    scoped(&store, "Session-a").await;
    let folder = safe_name("Session-a", "~access-");
    assert_eq!(directories(&*store, "~access-").await, [&*folder]);
    assert_ne!(folder, safe_name("Session-a", "~scope-"));
}

#[tokio::test]
async fn test_session_scoped_ls_rejects_parent_traversal() {
    let store = memory();
    let turn = scoped(&store, "session-a").await;
    save(&turn, "notes.txt", "AAA").await;
    let answer = call(&turn, "file_access_ls", json!({"directory": ".."})).await;
    assert!(answer.contains("Could not list directory"));
    assert_eq!(directories(&*store, "").await, ["~access-"]);
    assert_eq!(directories(&*store, "~access-").await, ["session-a"]);
}

#[tokio::test]
async fn test_session_scoped_grep_rejects_parent_traversal() {
    let turn = scoped(&memory(), "session-a").await;
    save(&turn, "notes.txt", "hello world").await;
    let search = json!({"regex_pattern": "hello", "directory": ".."});
    let answer = call(&turn, "file_access_grep", search).await;
    assert!(answer.contains("Could not search files"));
}

#[tokio::test]
async fn test_session_scoped_namespace_does_not_collide_with_file_memory() {
    let store = memory();
    let access = scoped(&store, "session-a").await;
    let notes = FileMemoryProvider::new(shared(&store));
    let notes = turn(&notes, &Session::with_id("session-a")).await;
    save(&access, "notes.txt", "ACCESS").await;
    let file = json!({"file_name": "notes.txt", "content": "MEMORY"});
    call(&notes, "file_memory_write", file).await;
    let folders: BTreeSet<_> = directories(&*store, "").await.into_iter().collect();
    let expected = ["session-a", "~access-"].map(str::to_owned);
    assert_eq!(folders, BTreeSet::from(expected));
    assert_eq!(read(&access, "notes.txt").await, "ACCESS");
    let file = json!({"file_name": "notes.txt"});
    let text = call(&notes, "file_memory_read", file).await;
    assert_eq!(text, "MEMORY");
}

#[tokio::test]
async fn test_scope_alone_enables_scoped_mode() {
    let store = memory();
    let provider = FileAccessProvider::new(shared(&store)).with_scope("tenant-1");
    let run = turn(&provider, &Session::with_id("session-a")).await;
    save(&run, "f.txt", "SCOPED").await;
    assert_eq!(directories(&*store, "").await, ["~access-"]);
    assert_eq!(directories(&*store, "~access-").await, ["tenant-1"]);
    assert_eq!(files(&*store, "~access-/tenant-1").await, ["f.txt"]);
    // The scope is enough, also without the id of a session.
    turn(&provider, &Session::with_id("")).await;
}
