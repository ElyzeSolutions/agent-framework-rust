//! The todo list: its form, its stores and its tools.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Arc, Weak};
use std::{fs, io};

use agent_framework_agent::files::MoveFile;
use agent_framework_core::Session;
use agent_framework_harness::todo::{
    TodoFileStore, TodoInput, TodoItem, TodoList, TodoProvider, TodoSessionStore, TodoStore,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::identifiers::COLLIDING;
use crate::support::{call, call_json, turn};

fn session() -> Session {
    Session::with_id("session-1")
}

fn state(session: &Session, key: &str) -> Value {
    session.get(key).unwrap().unwrap()
}

fn list(items: Vec<TodoItem>, next_id: i64) -> TodoList {
    TodoList::new(items, next_id)
}

fn owned_by(owner: &str) -> Session {
    let session = session();
    session.set("owner_id", json!(owner));
    session
}

#[test]
fn test_todo_item_round_trips_with_value_equality() {
    let raw = json!({
        "id": 1, "title": "Write tests", "description": "Cover the harness", "is_complete": false,
    });
    let item: TodoItem = serde_json::from_value(raw.clone()).unwrap();
    let same = TodoItem::new(1, "Write tests").with_description("Cover the harness");
    assert_eq!(item, same);
    assert_eq!(serde_json::to_value(&item).unwrap(), raw);
    assert!(format!("{item:?}").starts_with("TodoItem"));
}

#[test]
fn test_todo_input_round_trips_and_validates() {
    let raw = json!({"title": "  Write tests  ", "description": "Cover the harness"});
    let input = TodoInput::try_from(raw).unwrap();
    assert_eq!(input.title(), "Write tests");
    assert_eq!(
        serde_json::to_value(&input).unwrap(),
        json!({"title": "Write tests", "description": "Cover the harness"})
    );
    let error = TodoInput::new("   ").unwrap_err();
    assert!(error.message().contains("non-empty string"));
    let wrong = json!({"title": "Write tests", "description": 123});
    let error = TodoInput::try_from(wrong).unwrap_err();
    let expected = "description must be a string or null";
    assert!(error.message().contains(expected));
}

#[tokio::test]
async fn test_todo_session_store_initializes_and_round_trips_state() {
    let session = session();
    let store = TodoSessionStore;
    let empty = store.load(&session, "todo").await.unwrap();
    assert_eq!((empty.items(), empty.next_id()), (&[][..], 1));
    assert_eq!(state(&session, "todo"), json!({}));

    let item = TodoItem::new(1, "Ship feature").with_description("Use session storage");
    let saved = list(vec![item], 2);
    store.save(&session, "todo", saved.clone()).await.unwrap();
    let loaded = store.load(&session, "todo").await.unwrap();
    assert_eq!(loaded, saved);
    assert_eq!(loaded.next_id(), 2);
}

#[tokio::test]
async fn test_todo_file_store_round_trips_state() {
    let folder = tempfile::tempdir().unwrap();
    let session = owned_by("alice");
    let store = TodoFileStore::new(folder.path()).with_owner("owner_id", "user_", "todos");
    let item = TodoItem::new(1, "Ship feature").with_description("Use file storage");
    let saved = list(vec![item], 2);
    store.save(&session, "todo", saved.clone()).await.unwrap();
    assert_eq!(store.load(&session, "todo").await.unwrap(), saved);

    let path = folder
        .path()
        .join("user_alice/todos/session-1/todos.todo.json");
    let written: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    let item = json!({
        "id": 1, "title": "Ship feature", "description": "Use file storage", "is_complete": false,
    });
    assert_eq!(written, json!({"items": [item], "next_id": 2}));

    let nobody = Session::with_id("missing-owner");
    let error = store.load(&nobody, "todo").await.unwrap_err();
    assert!(error.message().contains("owner_id"));
}

#[tokio::test]
async fn test_todo_file_store_load_does_not_create_directories() {
    let folder = tempfile::tempdir().unwrap();
    let store = TodoFileStore::new(folder.path());
    let empty = store.load(&session(), "todo").await.unwrap();
    assert_eq!(empty, TodoList::default());
    assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 0);
}

#[tokio::test]
async fn test_todo_file_store_writes_state_atomically() {
    struct DiskFull;
    impl MoveFile for DiskFull {
        fn move_file(&self, _: &Path, _: &Path) -> io::Result<()> {
            Err(io::Error::other("disk full"))
        }
    }
    let folder = tempfile::tempdir().unwrap();
    let session = session();
    let store = TodoFileStore::new(folder.path());
    let first = list(vec![TodoItem::new(1, "Initial")], 2);
    store.save(&session, "todo", first).await.unwrap();
    let path = folder.path().join("session-1/todos.todo.json");
    let original = fs::read(&path).unwrap();

    let broken = store.with_mover(DiskFull);
    let second = list(vec![TodoItem::new(2, "Replacement")], 3);
    let error = broken.save(&session, "todo", second).await.unwrap_err();
    assert!(error.message().contains("disk full"), "{error}");
    assert_eq!(fs::read(&path).unwrap(), original);
    let files = fs::read_dir(path.parent().unwrap()).unwrap();
    assert_eq!(files.count(), 1);
}

#[tokio::test]
async fn test_todo_session_store_rejects_non_mapping_items() {
    let session = session();
    let items = json!([{"id": 1, "title": "Good"}, "bad"]);
    session.set("todo", json!({"items": items, "next_id": 2}));
    let error = TodoSessionStore.load(&session, "todo").await.unwrap_err();
    assert!(error.message().contains("index 1"), "{error}");
    assert!(error.message().ends_with("got str."), "{error}");
}

#[tokio::test]
async fn test_todo_session_store_rejects_malformed_state_types() {
    let cases = [
        (json!("not a dict"), "must be a dict"),
        (
            json!({"items": "not a list", "next_id": 1}),
            "non-list 'items'",
        ),
        (
            json!({"items": [], "next_id": "1"}),
            "non-integer 'next_id'",
        ),
    ];
    let session = session();
    for (state, expected) in cases {
        session.set("todo", state);
        let error = TodoSessionStore.load(&session, "todo").await.unwrap_err();
        assert!(error.message().contains(expected), "{error}");
    }
}

#[tokio::test]
async fn test_todo_stores_clamp_next_id_to_avoid_collisions() {
    let seeded = |id: i64| json!({"items": [{"id": id, "title": "Seeded"}], "next_id": 1});
    let in_state = Session::with_id("session-a");
    in_state.set("todo", seeded(5));
    let loaded = TodoSessionStore.load(&in_state, "todo").await.unwrap();
    assert_eq!(loaded.next_id(), 6);
    assert_eq!(loaded.items(), [TodoItem::new(5, "Seeded")]);

    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("session-b/todos.todo.json");
    fs::create_dir(path.parent().unwrap()).unwrap();
    fs::write(path, seeded(7).to_string()).unwrap();
    let store = TodoFileStore::new(folder.path());
    let in_file = Session::with_id("session-b");
    let loaded = store.load(&in_file, "todo").await.unwrap();
    assert_eq!(loaded.next_id(), 8);
    assert_eq!(loaded.items(), [TodoItem::new(7, "Seeded")]);
}

/// Python looks at the locks of the provider. Here the session itself tells whether somebody still holds it.
#[tokio::test]
async fn test_todo_provider_evicts_locks_when_session_is_garbage_collected() {
    #[derive(Serialize, Deserialize)]
    struct Witness {
        #[serde(skip)]
        #[expect(dead_code, reason = "only its end counts")]
        alive: Arc<()>,
    }

    let provider = TodoProvider::new();
    let session = session();
    let witness = Arc::new(());
    let weak: Weak<()> = Arc::downgrade(&witness);
    session.set("witness", Witness { alive: witness });
    let turn = turn(&provider, &session).await;
    let add = json!({"todos": [{"title": "One"}]});
    call(&turn, "todos_add", add).await;
    assert!(weak.upgrade().is_some());
    drop((turn, session));
    assert!(weak.upgrade().is_none());
    drop(provider);
}

#[tokio::test]
async fn test_todo_file_store_rejects_session_path_traversal() {
    let folder = tempfile::tempdir().unwrap();
    let session = Session::with_id("../escape");
    let store = TodoFileStore::new(folder.path());
    let saved = list(vec![TodoItem::new(1, "Escape")], 2);
    let error = store.save(&session, "todo", saved).await.unwrap_err();
    let expected = "session_id must not contain path separators";
    assert!(error.message().contains(expected), "{error}");
    assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 0);
}

#[tokio::test]
async fn test_todo_file_store_namespaces_state_by_source_id() {
    let folder = tempfile::tempdir().unwrap();
    let session = session();
    let store = TodoFileStore::new(folder.path());
    for source in ["first", "second"] {
        let saved = list(vec![TodoItem::new(1, source)], 2);
        store.save(&session, source, saved).await.unwrap();
    }
    for source in ["first", "second"] {
        let loaded = store.load(&session, source).await.unwrap();
        assert_eq!(loaded.items(), [TodoItem::new(1, source)]);
        let name = format!("session-1/todos.{source}.json");
        assert!(folder.path().join(name).exists());
    }
}

#[tokio::test]
async fn test_todo_provider_runs_with_file_store() {
    let folder = tempfile::tempdir().unwrap();
    let store = TodoFileStore::new(folder.path());
    let provider = TodoProvider::new().with_store(store);
    let turn = turn(&provider, &session()).await;
    let add = json!({"todos": [{"title": "Persist me"}]});
    call(&turn, "todos_add", add).await;

    let path = folder.path().join("session-1/todos.todo.json");
    let written: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    let items =
        json!([{"id": 1, "title": "Persist me", "description": null, "is_complete": false}]);
    assert_eq!(written, json!({"items": items, "next_id": 2}));
    assert_eq!(call_json(&turn, "todos_get_all", json!({})).await, items);
}

#[tokio::test]
async fn test_todo_provider_tools_manage_session_state() {
    let provider = TodoProvider::new();
    let turn = turn(&provider, &session()).await;
    let todos = json!([
        {"title": "  Write tests  ", "description": "  Cover stores  "},
        {"title": "Ship feature"},
    ]);
    let ship = json!({"id": 2, "title": "Ship feature", "description": null, "is_complete": false});
    let added = call_json(&turn, "todos_add", json!({"todos": todos})).await;
    let write = json!({"id": 1, "title": "Write tests", "description": "Cover stores", "is_complete": false});
    assert_eq!(added, json!([write, ship]));

    let done = json!({"items": [{"id": 1, "reason": "Tests written"}]});
    let completed = call_json(&turn, "todos_complete", done).await;
    assert_eq!(completed, json!({"completed": 1}));
    let remaining = call_json(&turn, "todos_get_remaining", json!({})).await;
    assert_eq!(remaining, json!([ship]));
    let removed = call_json(&turn, "todos_remove", json!({"ids": [2]})).await;
    assert_eq!(removed, json!({"removed": 1}));
    let all = call_json(&turn, "todos_get_all", json!({})).await;
    let write = json!({"id": 1, "title": "Write tests", "description": "Cover stores", "is_complete": true});
    assert_eq!(all, json!([write]));
}

#[tokio::test]
async fn test_todo_provider_serializes_concurrent_mutations() {
    let provider = TodoProvider::new();
    let turn = turn(&provider, &session()).await;
    let titles = |titles: &[&str]| json!({"todos": titles.iter().map(|title| json!({"title": title})).collect::<Vec<_>>()});
    let existing: Vec<_> = (1..=5).map(|index| format!("Existing {index}")).collect();
    let existing: Vec<_> = existing.iter().map(String::as_str).collect();
    call(&turn, "todos_add", titles(&existing)).await;

    let done: Vec<_> = (1..=5)
        .map(|id| json!({"id": id, "reason": "Done"}))
        .collect();
    tokio::join!(
        call(&turn, "todos_add", titles(&["Add A1", "Add A2"])),
        call(&turn, "todos_add", titles(&["Add B1", "Add B2"])),
        call(&turn, "todos_complete", json!({"items": done})),
    );
    let all = call_json(&turn, "todos_get_all", json!({})).await;
    let all: Vec<TodoItem> = serde_json::from_value(all).unwrap();
    let ids: Vec<_> = all.iter().map(|item| item.id).collect();
    assert_eq!(ids, (1..=9).collect::<Vec<_>>());
    let found: BTreeSet<_> = all.iter().map(|item| &*item.title).collect();
    let added = ["Add A1", "Add A2", "Add B1", "Add B2"];
    assert_eq!(found, existing.iter().copied().chain(added).collect());
    let done = all.iter().filter(|item| item.is_complete);
    let done: Vec<_> = done.map(|item| item.id).collect();
    assert_eq!(done, [1, 2, 3, 4, 5]);
}

#[test]
fn test_todo_file_store_derives_distinct_directories_for_colliding_owner_ids() {
    let store = TodoFileStore::new("base").with_owner("owner_id", "", "todos");
    let paths = COLLIDING.map(|owner| store.path_of(&owned_by(owner), "todo").unwrap());
    let small = paths
        .iter()
        .map(|path| path.to_string_lossy().to_lowercase());
    let different: BTreeSet<_> = small.collect();
    assert_eq!(different.len(), COLLIDING.len(), "{paths:?}");
    assert!(paths.iter().all(|path| path.starts_with("base")));
}

#[test]
fn test_todo_file_store_encodes_non_ascii_owner_ids() {
    let store = TodoFileStore::new("base").with_owner("owner_id", "", "todos");
    let paths = ["caf\u{e9}", "cafe\u{301}"].map(|owner| {
        let path = store.path_of(&owned_by(owner), "todo").unwrap();
        assert!(path.to_str().unwrap().is_ascii());
        path
    });
    assert_ne!(paths[0], paths[1]);
}

#[test]
fn test_todo_file_store_encodes_windows_reserved_stems_with_an_extension() {
    let store = TodoFileStore::new("base");
    let path = store.path_of(&Session::with_id("CON.txt"), "todo").unwrap();
    let folder = path.parent().unwrap().file_name().unwrap();
    assert!(folder.to_str().unwrap().starts_with("~todo-"));
}
