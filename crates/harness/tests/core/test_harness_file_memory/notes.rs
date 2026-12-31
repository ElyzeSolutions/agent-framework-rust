//! The tools for the notes.

use agent_framework_core::Session;
use agent_framework_harness::FileAccessProvider;
use agent_framework_harness::files::FileStore;
use serde_json::{Value, json};
use std::sync::Arc;

use super::{delete, list, memory, notes, read, save};
use crate::stores::{Changed, shared, text};
use crate::support::{call, call_json, turn};

fn note(name: &str, description: &Value) -> Value {
    json!([{"name": name, "type": "file", "description": description}])
}

#[tokio::test]
async fn test_save_read_delete_round_trip() {
    let turn = notes(memory()).await;
    let answer = save(&turn, "plan.md", "step 1").await;
    assert_eq!(answer, "File 'plan.md' written.");
    assert_eq!(read(&turn, "plan.md").await, "step 1");
    save(&turn, "plan.md", "step 2").await;
    assert_eq!(read(&turn, "plan.md").await, "step 2");
    assert_eq!(list(&turn).await, note("plan.md", &Value::Null));
    assert!(delete(&turn, "plan.md").await.contains("deleted"));
    assert!(read(&turn, "plan.md").await.contains("not found"));
    assert!(delete(&turn, "plan.md").await.contains("not found"));
}

#[tokio::test]
async fn test_description_sidecar_is_written_and_listed() {
    let store = memory();
    let turn = notes(shared(&store)).await;
    let what = "system architecture";
    let file = json!({"file_name": "arch.md", "content": "big content", "description": what});
    let answer = call(&turn, "file_memory_write", file).await;
    assert!(answer.contains("with description"));
    let sidecar = "session-1/arch_description.md";
    assert_eq!(text(&*store, sidecar).await, what);
    assert_eq!(list(&turn).await, note("arch.md", &json!(what)));
    // Without a description the old one goes away.
    save(&turn, "arch.md", "big content").await;
    assert_eq!(store.read(sidecar).await.unwrap(), None);
    assert_eq!(list(&turn).await, note("arch.md", &Value::Null));
}

#[tokio::test]
async fn test_delete_removes_sidecar() {
    let store = memory();
    let turn = notes(shared(&store)).await;
    let file = json!({"file_name": "arch.md", "content": "x", "description": "desc"});
    call(&turn, "file_memory_write", file).await;
    let sidecar = "session-1/arch_description.md";
    assert_eq!(text(&*store, sidecar).await, "desc");
    delete(&turn, "arch.md").await;
    assert_eq!(store.read(sidecar).await.unwrap(), None);
}

#[tokio::test]
async fn test_list_and_search_hide_internal_files() {
    let turn = notes(memory()).await;
    let file = json!({
        "file_name": "arch.md", "content": "architecture text", "description": "architecture",
    });
    call(&turn, "file_memory_write", file).await;
    assert_eq!(list(&turn).await, note("arch.md", &json!("architecture")));
    // The description and the list have the word too.
    let pattern = json!({"regex_pattern": "architecture"});
    let found = call_json(&turn, "file_memory_grep", pattern).await;
    assert_eq!(found.as_array().unwrap().len(), 1);
    assert_eq!(found[0]["file_name"], "arch.md");
}

#[tokio::test]
async fn test_memory_replace() {
    let turn = notes(memory()).await;
    let replace = async |arguments| call(&turn, "file_memory_replace", arguments).await;
    save(&turn, "a.md", "foo bar foo").await;
    let mut two = json!({"file_name": "a.md", "old_string": "foo", "new_string": "baz"});
    assert!(replace(two.clone()).await.contains("2 times"));
    two["replace_all"] = json!(true);
    assert!(replace(two).await.contains("2 occurrence"));
    assert_eq!(read(&turn, "a.md").await, "baz bar baz");

    save(&turn, "u.md", "alpha beta gamma").await;
    let one = json!({"file_name": "u.md", "old_string": "beta", "new_string": "BETA"});
    assert!(replace(one).await.contains("1 occurrence"));
    assert_eq!(read(&turn, "u.md").await, "alpha BETA gamma");

    for name in ["memories.md", "a_description.md"] {
        let own = json!({"file_name": name, "old_string": "x", "new_string": "y"});
        assert!(replace(own).await.contains("reserved for internal use"));
    }
}

#[tokio::test]
async fn test_memory_replace_lines() {
    let turn = notes(memory()).await;
    let edit = async |name: &str, edits: Value| {
        let arguments = json!({"file_name": name, "edits": edits});
        call(&turn, "file_memory_replace_lines", arguments).await
    };
    save(&turn, "a.md", "one\ntwo\nthree").await;
    let answer = edit("a.md", json!([{"line_number": 2, "new_line": "TWO\n"}])).await;
    assert!(answer.contains("1 line"));
    assert_eq!(read(&turn, "a.md").await, "one\nTWO\nthree");

    save(&turn, "a.md", "a\nb\nc\n").await;
    let two = json!([
        {"line_number": 1, "new_line": ""},
        {"line_number": 2, "new_line": "b1\nb2\n"},
    ]);
    edit("a.md", two).await;
    assert_eq!(read(&turn, "a.md").await, "b1\nb2\nc\n");

    let one = |number: i64| json!([{"line_number": number, "new_line": "x"}]);
    let twice = json!([
        {"line_number": 1, "new_line": "x"},
        {"line_number": 1, "new_line": "y"},
    ]);
    for (name, edits, words) in [
        ("a.md", one(9), "out of range"),
        ("memories.md", one(1), "reserved for internal use"),
        ("a.md", json!([]), "At least one line edit"),
        ("a.md", twice, "Duplicate"),
    ] {
        let answer = edit(name, edits).await;
        assert!(answer.contains(words), "{answer}");
    }
}

#[tokio::test]
async fn test_providers_sharing_a_store_keep_concurrent_edits() {
    let inner = memory();
    let store = Changed::slow(shared(&inner));
    let (first, second) = (notes(Arc::clone(&store)).await, notes(store).await);
    save(&first, "notes.md", "A=0\nB=0\n").await;
    let text_edit = json!({"file_name": "notes.md", "old_string": "A=0", "new_string": "A=1"});
    let line_edit = json!([{"line_number": 2, "new_line": "B=1\n"}]);
    let line_edit = json!({"file_name": "notes.md", "edits": line_edit});
    let answers = tokio::join!(
        call(&first, "file_memory_replace", text_edit),
        call(&second, "file_memory_replace_lines", line_edit),
    );
    assert_eq!(answers.0, "Replaced 1 occurrence(s) in 'notes.md'.");
    assert_eq!(answers.1, "Replaced 1 line(s) in 'notes.md'.");
    assert_eq!(text(&*inner, "session-1/notes.md").await, "A=1\nB=1\n");
}

#[tokio::test]
async fn test_file_access_and_memory_providers_sharing_a_store_keep_concurrent_edits() {
    let inner = memory();
    let store = Changed::slow(shared(&inner));
    let access = FileAccessProvider::new(Arc::clone(&store));
    let access = turn(&access, &Session::with_id("session-1")).await;
    let own = notes(store).await;
    save(&own, "notes.md", "A=0\nB=0\n").await;
    let one = json!({"file_name": "notes.md", "old_string": "A=0", "new_string": "A=1"});
    let path = "session-1/notes.md";
    let two = json!({"file_name": path, "old_string": "B=0", "new_string": "B=1"});
    let answers = tokio::join!(
        call(&own, "file_memory_replace", one),
        call(&access, "file_access_replace", two),
    );
    assert!(answers.0.starts_with("Replaced 1 "));
    assert!(answers.1.starts_with("Replaced 1 "));
    assert_eq!(text(&*inner, path).await, "A=1\nB=1\n");
}

#[tokio::test]
async fn test_file_memory_replace_lines_honours_expected_line() {
    let store = memory();
    let turn = notes(shared(&store)).await;
    save(&turn, "notes.md", "one\ntwo\nthree\n").await;
    let edit = async |number: i64, line: &str| {
        let edits = json!([{"line_number": number, "new_line": line, "expected_line": "two"}]);
        let arguments = json!({"file_name": "notes.md", "edits": edits});
        call(&turn, "file_memory_replace_lines", arguments).await
    };
    let refused = edit(3, "X\n").await;
    assert!(refused.contains("does not match the expected text"));
    edit(2, "TWO\n").await;
    let path = "session-1/notes.md";
    assert_eq!(text(&*store, path).await, "one\nTWO\nthree\n");
}
