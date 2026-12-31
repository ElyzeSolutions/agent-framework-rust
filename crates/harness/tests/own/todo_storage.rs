//! A successful save must leave the list readable.

use agent_framework_core::Session;
use agent_framework_harness::todo::{
    TodoFileStore, TodoItem, TodoList, TodoSessionStore, TodoStore,
};

#[tokio::test]
#[ignore = "finding 7"]
async fn saving_an_unreadable_todo_cannot_destroy_the_previous_list() {
    let folder = tempfile::tempdir().unwrap();
    let file = TodoFileStore::new(folder.path());
    let stores: [&dyn TodoStore; 2] = [&TodoSessionStore, &file];
    let session = Session::with_id("s");
    let mut broken = Vec::new();
    for (name, store) in ["session", "file"].into_iter().zip(stores) {
        let good = TodoList::new(vec![TodoItem::new(1, "first")], 2);
        store.save(&session, "todos", good).await.unwrap();
        let mut list = store
            .load(&session, "todos")
            .await
            .unwrap()
            .items()
            .to_vec();
        list.push(TodoItem::new(2, "  "));
        let saved = store.save(&session, "todos", TodoList::new(list, 3)).await;
        if saved.is_ok() && store.load(&session, "todos").await.is_err() {
            broken.push(name);
        }
    }
    assert!(broken.is_empty(), "successful save broke {broken:?}");
}
