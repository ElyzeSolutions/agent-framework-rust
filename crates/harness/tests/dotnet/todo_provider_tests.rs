use std::sync::{Arc, Mutex};

use agent_framework_core::{Session, Turn};
use agent_framework_harness::todo::{TodoItem, TodoProvider};
use serde_json::{Value, json};

use crate::support::{call_json, instructions, messages, turn};

async fn add(turn: &Turn, titles: &[&str]) {
    let todos: Vec<_> = titles.iter().map(|title| json!({"title": title})).collect();
    let added = call_json(turn, "todos_add", json!({"todos": todos})).await;
    assert_eq!(added.as_array().unwrap().len(), titles.len());
}

fn done(ids: &[i64]) -> Value {
    let items = ids.iter().map(|id| json!({"id": id, "reason": "Done"}));
    json!({"items": items.collect::<Vec<_>>()})
}

#[tokio::test]
async fn complete_todos_marks_multiple_items_complete_async() {
    let (provider, session) = (TodoProvider::new(), Session::new());
    let turn = turn(&provider, &session).await;
    add(&turn, &["First", "Second", "Third"]).await;
    let completed = call_json(&turn, "todos_complete", done(&[1, 3])).await;
    assert_eq!(completed, json!({"completed": 2}));
    let items = provider.items(&session).await.unwrap();
    let states: Vec<_> = items.iter().map(|item| item.is_complete).collect();
    assert_eq!(states, [true, false, true]);
}

#[tokio::test]
async fn complete_todos_returns_zero_for_missing_ids_async() {
    let turn = turn(&TodoProvider::new(), &Session::new()).await;
    let completed = call_json(&turn, "todos_complete", done(&[999])).await;
    assert_eq!(completed, json!({"completed": 0}));
}

#[tokio::test]
async fn remove_todos_removes_multiple_items_async() {
    let (provider, session) = (TodoProvider::new(), Session::new());
    let turn = turn(&provider, &session).await;
    add(&turn, &["First", "Second", "Third"]).await;
    let removed = call_json(&turn, "todos_remove", json!({"ids": [1, 3]})).await;
    assert_eq!(removed, json!({"removed": 2}));
    let items = provider.items(&session).await.unwrap();
    assert_eq!(items, [TodoItem::new(2, "Second")]);
}

#[tokio::test]
async fn remove_todos_returns_zero_for_missing_ids_async() {
    let turn = turn(&TodoProvider::new(), &Session::new()).await;
    let removed = call_json(&turn, "todos_remove", json!({"ids": [999]})).await;
    assert_eq!(removed, json!({"removed": 0}));
}

#[tokio::test]
async fn options_custom_instructions_overrides_default_async() {
    let provider = TodoProvider::new().with_instructions("Custom todo instructions.");
    let turn = turn(&provider, &Session::new()).await;
    assert_eq!(instructions(&turn), "Custom todo instructions.");
}

#[tokio::test]
async fn options_null_uses_default_instructions_async() {
    let turn = turn(&TodoProvider::new(), &Session::new()).await;
    assert!(instructions(&turn).contains("todo list"));
}

#[tokio::test]
async fn provide_ai_context_async_injects_empty_todo_message_async() {
    let turn = turn(&TodoProvider::new(), &Session::new()).await;
    assert_eq!(messages(&turn), ["### Current todo list\n- none yet"]);
}

#[tokio::test]
async fn provide_ai_context_async_injects_todo_list_message_async() {
    let (provider, session) = (TodoProvider::new(), Session::new());
    let first = turn(&provider, &session).await;
    let todos = json!([{"title": "First"}, {"title": "Second", "description": "Has details"}]);
    call_json(&first, "todos_add", json!({"todos": todos})).await;
    call_json(&first, "todos_complete", done(&[1])).await;
    let second = turn(&provider, &session).await;
    let expected = "### Current todo list\n- 1 [done] First\n- 2 [open] Second: Has details";
    assert_eq!(messages(&second), [expected]);
}

#[tokio::test]
async fn provide_ai_context_async_suppress_todo_list_message_no_message_injected_async() {
    let provider = TodoProvider::new().without_list_message();
    let turn = turn(&provider, &Session::new()).await;
    assert_eq!(messages(&turn), [""; 0]);
    // The model can still ask for the list.
    assert_eq!(turn.tools.len(), 5);
}

#[tokio::test]
async fn provide_ai_context_async_custom_todo_list_message_builder_uses_custom_formatter_async() {
    let write = |items: &[TodoItem]| format!("Custom: {} items", items.len());
    let provider = TodoProvider::new().with_list_message(write);
    let session = Session::new();
    let first = turn(&provider, &session).await;
    add(&first, &["Task A"]).await;
    let second = turn(&provider, &session).await;
    assert_eq!(messages(&second), ["Custom: 1 items"]);
}

/// The order of the two settings does not count.
#[tokio::test]
async fn provide_ai_context_async_suppress_wins_over_builder_no_message_injected_async() {
    let write = |_: &[TodoItem]| "Should not appear".to_owned();
    let hidden = TodoProvider::new().without_list_message();
    let written = TodoProvider::new().with_list_message(write);
    for provider in [
        hidden.with_list_message(write),
        written.without_list_message(),
    ] {
        let turn = turn(&provider, &Session::new()).await;
        assert_eq!(messages(&turn), [""; 0]);
    }
}

/// The program gets the list to read it. What it does with a copy does not change the session.
#[tokio::test]
async fn provide_ai_context_async_builder_receives_snapshot_mutation_does_not_affect_state_async() {
    let seen: Arc<Mutex<Vec<TodoItem>>> = Arc::default();
    let copy = Arc::clone(&seen);
    let provider = TodoProvider::new().with_list_message(move |items| {
        *copy.lock().unwrap() = items.to_vec();
        "snapshot test".to_owned()
    });
    let session = Session::new();
    let first = turn(&provider, &session).await;
    add(&first, &["Original"]).await;
    turn(&provider, &session).await;
    assert_eq!(seen.lock().unwrap().drain(..).count(), 1);
    let items = provider.items(&session).await.unwrap();
    assert_eq!(items, [TodoItem::new(1, "Original")]);
}
