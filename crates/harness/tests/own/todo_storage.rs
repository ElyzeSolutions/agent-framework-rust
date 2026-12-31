//! A list that a store takes can be loaded again.

use agent_framework_core::Session;
use agent_framework_core::types::ErrorKind;
use agent_framework_harness::todo::{
    TodoFileStore, TodoItem, TodoList, TodoSessionStore, TodoStore,
};

fn list(titles: &[&str]) -> TodoList {
    let items = (1..).zip(titles);
    TodoList::new(
        items.map(|(id, title)| TodoItem::new(id, *title)).collect(),
        1,
    )
}

#[tokio::test]
async fn a_list_that_nobody_can_load_again_does_not_replace_the_old_one() {
    let folder = tempfile::tempdir().unwrap();
    let file = TodoFileStore::new(folder.path());
    let stores: [&dyn TodoStore; 2] = [&TodoSessionStore, &file];
    let session = Session::with_id("s");
    for store in stores {
        let good = list(&["first"]);
        store.save(&session, "todos", good.clone()).await.unwrap();
        for blank in ["", "  ", "\n\t"] {
            let bad = list(&["first", blank, "third"]);
            let error = store.save(&session, "todos", bad).await.unwrap_err();
            assert_eq!(error.kind(), ErrorKind::InvalidValue);
            assert!(error.to_string().contains("index 1"), "{error}");
            assert_eq!(store.load(&session, "todos").await.unwrap(), good);
        }
    }
}

#[tokio::test]
async fn a_saved_list_comes_back_unchanged() {
    let folder = tempfile::tempdir().unwrap();
    let file = TodoFileStore::new(folder.path());
    let stores: [&dyn TodoStore; 2] = [&TodoSessionStore, &file];
    let session = Session::with_id("s");
    let mut done = TodoItem::new(-3, " spaces stay ").with_description("");
    done.is_complete = true;
    let items = vec![
        TodoItem::new(7, "\u{0} \"x\"\r\n"),
        done,
        TodoItem::new(i64::MAX, "last"),
    ];
    let list = TodoList::new(items, 0);
    for store in stores {
        store.save(&session, "todos", list.clone()).await.unwrap();
        assert_eq!(store.load(&session, "todos").await.unwrap(), list);
    }
}
