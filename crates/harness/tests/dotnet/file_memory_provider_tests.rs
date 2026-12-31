use std::sync::Arc;

use agent_framework_core::{Session, Turn};
use agent_framework_harness::FileMemoryProvider;
use agent_framework_harness::files::{FileStore, MemoryFileStore};
use agent_framework_testkit::in_time;
use futures_util::future::join_all;
use serde_json::json;

use crate::stores::{Changed, text, write};
use crate::support::{call, call_json, messages, turn};

/// The folder of the notes. .NET has them at the root of the store, and Python and Rust in a folder for each session.
const FOLDER: &str = "session-1";

async fn tools(store: &Arc<dyn FileStore>) -> Turn {
    let provider = FileMemoryProvider::new(Arc::clone(store));
    turn(&provider, &Session::with_id(FOLDER)).await
}

fn memory() -> Arc<dyn FileStore> {
    Arc::new(MemoryFileStore::new())
}

async fn save(turn: &Turn, name: &str, content: &str) -> String {
    let file = json!({"file_name": name, "content": content});
    call(turn, "file_memory_write", file).await
}

async fn delete(turn: &Turn, name: &str) -> String {
    call(turn, "file_memory_delete", json!({"file_name": name})).await
}

async fn index(store: &dyn FileStore) -> String {
    text(store, &format!("{FOLDER}/memories.md")).await
}

#[tokio::test]
async fn search_files_with_file_pattern_filters_results_async() {
    let store = memory();
    for name in ["notes.md", "data.txt"] {
        write(&*store, &format!("{FOLDER}/{name}"), "Important data").await;
    }
    let query = json!({"regex_pattern": "Important", "glob_pattern": "*.md"});
    let found = call_json(&tools(&store).await, "file_memory_grep", query).await;
    assert_eq!(found.as_array().unwrap().len(), 1);
    assert_eq!(found[0]["file_name"], "notes.md");
}

#[tokio::test]
async fn save_file_double_dots_in_file_name_allowed_async() {
    let store = memory();
    save(&tools(&store).await, "notes..md", "Content").await;
    let saved = text(&*store, &format!("{FOLDER}/notes..md")).await;
    assert_eq!(saved, "Content");
}

#[tokio::test]
async fn delete_file_updates_memory_index_async() {
    let store = memory();
    let turn = tools(&store).await;
    save(&turn, "notes.md", "Content").await;
    save(&turn, "other.md", "Other").await;
    delete(&turn, "notes.md").await;
    let index = index(&*store).await;
    assert!(!index.contains("notes.md"));
    assert!(index.contains("**other.md**"));
}

#[tokio::test]
async fn provide_ai_context_async_no_files_no_message_injected_async() {
    let turn = tools(&memory()).await;
    assert_eq!(messages(&turn), [""; 0]);
}

#[tokio::test]
async fn replace_non_existent_file_returns_not_found_async() {
    let turn = tools(&memory()).await;
    let change = json!({"file_name": "missing.md", "old_string": "x", "new_string": "y"});
    let answer = call(&turn, "file_memory_replace", change).await;
    assert!(answer.contains("not found"), "{answer}");
}

/// The tool of .NET throws. Here, as in Python, the model reads what is wrong.
#[tokio::test]
async fn replace_lines_out_of_range_throws_async() {
    let store = memory();
    let turn = tools(&store).await;
    save(&turn, "notes.md", "line1\nline2").await;
    let edits = json!([{"line_number": 5, "new_line": "X"}]);
    let arguments = json!({"file_name": "notes.md", "edits": edits});
    let answer = call(&turn, "file_memory_replace_lines", arguments).await;
    assert!(answer.contains("out of range"), "{answer}");
    let saved = text(&*store, &format!("{FOLDER}/notes.md")).await;
    assert_eq!(saved, "line1\nline2");
}

#[tokio::test]
async fn write_reserved_internal_file_name_throws_async() {
    let store = memory();
    let answer = save(&tools(&store).await, "memories.md", "Content").await;
    assert!(answer.contains("reserved for internal use"), "{answer}");
    let has_file = store.has_file(&format!("{FOLDER}/memories.md")).await;
    assert!(!has_file.unwrap());
}

#[tokio::test]
async fn concurrent_saves_produce_consistent_index_async() {
    let store = Changed::slow(memory());
    let turn = tools(&store).await;
    let saves = (0..20).map(|number| {
        let file = json!({
            "file_name": format!("file{number}.md"),
            "content": format!("Content {number}"),
            "description": format!("Description {number}"),
        });
        call(&turn, "file_memory_write", file)
    });
    in_time(join_all(saves)).await;
    let index = index(&*store).await;
    for number in 0..20 {
        assert!(index.contains(&format!("**file{number}.md**")), "{index}");
    }
}

#[tokio::test]
async fn concurrent_save_and_delete_produce_consistent_index_async() {
    let store = Changed::slow(memory());
    let turn = tools(&store).await;
    for number in 0..5 {
        save(&turn, &format!("delete{number}.md"), "To be deleted").await;
    }
    let both = (0..5).map(async |number| {
        let (kept, old) = (format!("keep{number}.md"), format!("delete{number}.md"));
        tokio::join!(save(&turn, &kept, "Kept"), delete(&turn, &old))
    });
    in_time(join_all(both)).await;
    let index = index(&*store).await;
    for number in 0..5 {
        assert!(index.contains(&format!("**keep{number}.md**")), "{index}");
        assert!(!index.contains(&format!("delete{number}.md")), "{index}");
    }
}
