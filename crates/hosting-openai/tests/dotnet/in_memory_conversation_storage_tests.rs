use std::sync::Arc;

use agent_framework_core::types::JsonMap;
use agent_framework_hosting::Owner;
use agent_framework_hosting_openai::Page;
use agent_framework_hosting_openai::conversations::{
    Conversation, ConversationStore, MemoryConversations,
};
use serde_json::{Value, json};

struct Storage {
    store: MemoryConversations,
    owner: Owner,
}

const ID: &str = "conv_test123";

fn conversation(id: &str, agent: &str) -> Conversation {
    let mut metadata = JsonMap::new();
    metadata.insert("agent_id".to_owned(), json!(agent));
    Conversation {
        id: id.to_owned(),
        created_at: 1_700_000_000,
        metadata,
    }
}

impl Storage {
    fn empty() -> Self {
        Self {
            store: MemoryConversations::default(),
            owner: Owner::new("ana").unwrap(),
        }
    }

    /// With one conversation and this many items: `msg_001`, `msg_002`, …
    async fn with(items: usize) -> Self {
        let storage = Self::empty();
        assert!(storage.create(ID).await);
        for number in 1..=items {
            assert!(storage.add(ID, &format!("msg_{number:03}")).await.unwrap());
        }
        storage
    }

    async fn create(&self, id: &str) -> bool {
        self.store
            .create(&self.owner, &conversation(id, "one"))
            .await
            .unwrap()
    }

    async fn get(&self, id: &str) -> Option<Conversation> {
        self.store.get(&self.owner, id).await.unwrap()
    }

    async fn add(&self, id: &str, item: &str) -> agent_framework_core::types::Result<bool> {
        let item = json!({"id": item, "type": "message", "role": "user", "content": []});
        self.store.add(&self.owner, id, vec![item]).await
    }

    async fn item(&self, id: &str, item: &str) -> Option<Value> {
        self.store.item(&self.owner, id, item).await.unwrap()
    }

    /// The ids of a page, and whether there are more.
    async fn page(&self, page: &Page) -> (Vec<String>, bool) {
        let part = self
            .store
            .items(&self.owner, ID, page)
            .await
            .unwrap()
            .unwrap();
        let ids = part
            .items
            .iter()
            .map(|item| item["id"].as_str().unwrap().to_owned());
        (ids.collect(), part.has_more)
    }
}

#[tokio::test]
async fn create_conversation_async_success_async() {
    let storage = Storage::empty();
    assert!(storage.create(ID).await);
    let found = storage.get(ID).await.unwrap();
    assert_eq!((found.id.as_str(), found.created_at), (ID, 1_700_000_000));
    assert_eq!(found.metadata["agent_id"], "one");
}

#[tokio::test]
async fn create_conversation_async_duplicate_id_throws_invalid_operation_exception_async() {
    let storage = Storage::with(1).await;
    assert!(!storage.create(ID).await);
    // The one that was there did not change.
    assert!(storage.item(ID, "msg_001").await.is_some());
}

#[tokio::test]
async fn get_conversation_async_existing_conversation_returns_conversation_async() {
    assert_eq!(
        Storage::with(0).await.get(ID).await,
        Some(conversation(ID, "one"))
    );
}

#[tokio::test]
async fn get_conversation_async_non_existent_conversation_returns_null_async() {
    assert_eq!(Storage::empty().get(ID).await, None);
}

#[tokio::test]
async fn update_conversation_async_existing_conversation_updates_successfully_async() {
    let storage = Storage::with(0).await;
    let changed = conversation(ID, "two");
    assert!(
        storage
            .store
            .update(&storage.owner, &changed)
            .await
            .unwrap()
    );
    assert_eq!(storage.get(ID).await, Some(changed));
}

#[tokio::test]
async fn update_conversation_async_non_existent_conversation_returns_null_async() {
    let storage = Storage::empty();
    assert!(
        !storage
            .store
            .update(&storage.owner, &conversation(ID, "one"))
            .await
            .unwrap()
    );
    assert_eq!(storage.get(ID).await, None);
}

#[tokio::test]
async fn delete_conversation_async_existing_conversation_returns_true_async() {
    let storage = Storage::with(1).await;
    assert!(storage.store.delete(&storage.owner, ID).await.unwrap());
    assert_eq!(storage.get(ID).await, None);
    assert_eq!(storage.item(ID, "msg_001").await, None);
}

#[tokio::test]
async fn delete_conversation_async_non_existent_conversation_returns_false_async() {
    let storage = Storage::empty();
    assert!(!storage.store.delete(&storage.owner, ID).await.unwrap());
}

#[tokio::test]
async fn add_items_async_success_async() {
    let storage = Storage::with(1).await;
    assert_eq!(storage.item(ID, "msg_001").await.unwrap()["role"], "user");
}

#[tokio::test]
async fn add_items_async_non_existent_conversation_throws_invalid_operation_exception_async() {
    assert!(!Storage::empty().add(ID, "msg_001").await.unwrap());
}

#[tokio::test]
async fn add_items_async_duplicate_item_id_throws_invalid_operation_exception_async() {
    let storage = Storage::with(1).await;
    let error = storage.add(ID, "msg_001").await.unwrap_err();
    assert!(error.message().contains("already"), "{error}");
}

#[tokio::test]
async fn get_item_async_existing_item_returns_item_async() {
    let storage = Storage::with(2).await;
    assert_eq!(storage.item(ID, "msg_002").await.unwrap()["id"], "msg_002");
}

#[tokio::test]
async fn get_item_async_non_existent_item_returns_null_async() {
    assert_eq!(Storage::with(1).await.item(ID, "msg_none").await, None);
}

#[tokio::test]
async fn get_item_async_non_existent_conversation_returns_null_async() {
    assert_eq!(Storage::empty().item(ID, "msg_001").await, None);
}

#[tokio::test]
async fn list_items_async_default_parameters_returns_descending_order_async() {
    let page = Storage::with(3).await.page(&Page::default()).await;
    assert_eq!(
        page,
        (
            vec!["msg_003".into(), "msg_002".into(), "msg_001".into()],
            false
        )
    );
}

#[tokio::test]
async fn list_items_async_ascending_order_returns_correct_order_async() {
    let page = Page {
        newest_first: false,
        ..Page::default()
    };
    let page = Storage::with(2).await.page(&page).await;
    assert_eq!(page.0, ["msg_001", "msg_002"]);
}

#[tokio::test]
async fn list_items_async_with_limit_returns_correct_page_size_async() {
    let page = Page {
        limit: 5,
        ..Page::default()
    };
    let (ids, has_more) = Storage::with(10).await.page(&page).await;
    assert_eq!((ids.len(), has_more), (5, true));
    assert_eq!((ids[0].as_str(), ids[4].as_str()), ("msg_010", "msg_006"));
}

#[tokio::test]
async fn list_items_async_with_after_returns_next_page_async() {
    let page = Page {
        limit: 5,
        after: Some("msg_006".into()),
        ..Page::default()
    };
    let (ids, has_more) = Storage::with(10).await.page(&page).await;
    assert_eq!((ids.len(), has_more), (5, false));
    assert_eq!((ids[0].as_str(), ids[4].as_str()), ("msg_005", "msg_001"));
}

#[tokio::test]
async fn list_items_async_limit_clamping_clamps_to_valid_range_async() {
    let storage = Storage::with(5).await;
    for (limit, expected) in [(200, 5), (0, 1)] {
        let page = Page {
            limit,
            ..Page::default()
        };
        assert_eq!(storage.page(&page).await.0.len(), expected);
    }
}

#[tokio::test]
async fn list_items_async_empty_conversation_returns_empty_list_async() {
    let page = Storage::with(0).await.page(&Page::default()).await;
    assert_eq!(page, (Vec::new(), false));
}

#[tokio::test]
async fn list_items_async_non_existent_conversation_throws_invalid_operation_exception_async() {
    let storage = Storage::empty();
    let part = storage
        .store
        .items(&storage.owner, ID, &Page::default())
        .await;
    assert_eq!(part.unwrap(), None);
}

#[tokio::test]
async fn delete_item_async_existing_item_returns_true_async() {
    let storage = Storage::with(2).await;
    assert!(
        storage
            .store
            .delete_item(&storage.owner, ID, "msg_001")
            .await
            .unwrap()
    );
    assert_eq!(storage.item(ID, "msg_001").await, None);
    assert_eq!(storage.page(&Page::default()).await.0, ["msg_002"]);
}

#[tokio::test]
async fn delete_item_async_non_existent_item_returns_false_async() {
    let storage = Storage::with(1).await;
    assert!(
        !storage
            .store
            .delete_item(&storage.owner, ID, "msg_none")
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn delete_item_async_non_existent_conversation_returns_false_async() {
    let storage = Storage::empty();
    assert!(
        !storage
            .store
            .delete_item(&storage.owner, ID, "msg_001")
            .await
            .unwrap()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_operations_thread_safe_async() {
    let storage = Arc::new(Storage::with(0).await);
    let tasks = (0..100).map(|number| {
        let storage = Arc::clone(&storage);
        tokio::spawn(async move { storage.add(ID, &format!("msg_{number:03}")).await })
    });
    for task in tasks.collect::<Vec<_>>() {
        assert!(task.await.unwrap().unwrap());
    }
    let page = Page {
        limit: 100,
        ..Page::default()
    };
    assert_eq!(storage.page(&page).await.0.len(), 100);
}
