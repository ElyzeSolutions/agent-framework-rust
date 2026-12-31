//! .NET has an index of its own next to the store. Here the store answers this question, so both can never differ.

use std::sync::Arc;

use agent_framework_hosting::Owner;
use agent_framework_hosting_openai::conversations::{
    Conversation, ConversationStore, MemoryConversations,
};
use serde_json::json;

struct Index {
    store: MemoryConversations,
    owner: Owner,
}

impl Index {
    fn new() -> Self {
        Self {
            store: MemoryConversations::default(),
            owner: Owner::new("ana").unwrap(),
        }
    }

    async fn add(&self, agent: &str, id: &str) -> bool {
        let metadata = json!({"agent_id": agent});
        let new = Conversation {
            id: id.to_owned(),
            created_at: 1,
            metadata: metadata.as_object().unwrap().clone(),
        };
        self.store.create(&self.owner, &new).await.unwrap()
    }

    async fn remove(&self, id: &str) -> bool {
        self.store.delete(&self.owner, id).await.unwrap()
    }

    /// The conversations of the agent, the oldest one first.
    async fn of(&self, agent: &str) -> Vec<String> {
        let found = self.store.of_agent(&self.owner, agent).await.unwrap();
        found
            .into_iter()
            .rev()
            .map(|conversation| conversation.id)
            .collect()
    }
}

#[tokio::test]
async fn add_conversation_async_success_async() {
    let index = Index::new();
    assert!(index.add("agent", "conv_1").await);
    assert_eq!(index.of("agent").await, ["conv_1"]);
}

#[tokio::test]
async fn add_conversation_async_multiple_conversations_adds_all_async() {
    let index = Index::new();
    for id in ["conv_1", "conv_2", "conv_3"] {
        index.add("agent", id).await;
    }
    assert_eq!(index.of("agent").await, ["conv_1", "conv_2", "conv_3"]);
}

#[tokio::test]
async fn add_conversation_async_multiple_agents_isolates_conversations_async() {
    let index = Index::new();
    index.add("one", "conv_1").await;
    index.add("two", "conv_2").await;
    assert_eq!(index.of("one").await, ["conv_1"]);
    assert_eq!(index.of("two").await, ["conv_2"]);
}

#[tokio::test]
async fn remove_conversation_async_existing_conversation_removes_successfully_async() {
    let index = Index::new();
    index.add("agent", "conv_1").await;
    assert!(index.remove("conv_1").await);
    let rest = index.of("agent").await;
    assert!(rest.is_empty(), "{rest:?}");
}

#[tokio::test]
async fn remove_conversation_async_non_existent_conversation_no_error_async() {
    assert!(!Index::new().remove("conv_1").await);
}

#[tokio::test]
async fn remove_conversation_async_one_of_many_removes_only_targeted_async() {
    let index = Index::new();
    for id in ["conv_1", "conv_2", "conv_3"] {
        index.add("agent", id).await;
    }
    index.remove("conv_2").await;
    assert_eq!(index.of("agent").await, ["conv_1", "conv_3"]);
}

#[tokio::test]
async fn get_conversation_ids_async_empty_index_returns_empty_list_async() {
    let rest = Index::new().of("agent").await;
    assert!(rest.is_empty(), "{rest:?}");
}

#[tokio::test]
async fn get_conversation_ids_async_non_existent_agent_returns_empty_list_async() {
    let index = Index::new();
    index.add("agent", "conv_1").await;
    let rest = index.of("another").await;
    assert!(rest.is_empty(), "{rest:?}");
}

#[tokio::test]
async fn get_conversation_ids_async_after_multiple_adds_and_removes_returns_correct_list_async() {
    let index = Index::new();
    index.add("agent", "conv_1").await;
    index.add("agent", "conv_2").await;
    index.remove("conv_1").await;
    index.add("agent", "conv_3").await;
    index.remove("conv_2").await;
    index.add("agent", "conv_4").await;
    assert_eq!(index.of("agent").await, ["conv_3", "conv_4"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_operations_thread_safe_async() {
    let index = Arc::new(Index::new());
    let tasks = (0..100).map(|number| {
        let index = Arc::clone(&index);
        tokio::spawn(async move { index.add("agent", &format!("conv_{number}")).await })
    });
    for task in tasks.collect::<Vec<_>>() {
        assert!(task.await.unwrap());
    }
    assert_eq!(index.of("agent").await.len(), 100);
}

#[tokio::test]
async fn add_conversation_async_duplicate_conversation_does_not_add_multiple_times_async() {
    let index = Index::new();
    assert!(index.add("agent", "conv_1").await);
    assert!(!index.add("agent", "conv_1").await);
    assert_eq!(index.of("agent").await, ["conv_1"]);
}
