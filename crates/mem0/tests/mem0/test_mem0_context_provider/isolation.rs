//! One person never gets the memories of another one.

mod test_cross_user_isolation {
    use std::sync::{Arc, Mutex};

    use agent_framework_core::types::{JsonMap, Message};
    use agent_framework_mem0::{Mem0Provider, MemoryScope};
    use agent_framework_testkit::{FakeTransport, HttpReply};
    use serde_json::{Value, json};

    use crate::support::{added, after, before, platform};

    /// A platform that keeps memories. A search finds each memory that has all of its filters.
    fn memory_service() -> FakeTransport {
        let stored: Arc<Mutex<Vec<JsonMap>>> = Arc::default();
        FakeTransport::new().otherwise(HttpReply::decide(move |request| {
            let mut stored = stored.lock().unwrap();
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            let filters = body["filters"].as_object().unwrap();
            if request.path == "v3/memories/add/" {
                for message in body["messages"].as_array().unwrap() {
                    let mut memory = filters.clone();
                    memory.insert("id".to_owned(), stored.len().into());
                    memory.insert("memory".to_owned(), message["content"].clone());
                    stored.push(memory);
                }
                return HttpReply::json(&json!({}));
            }
            let fits =
                |memory: &&JsonMap| filters.iter().all(|(key, id)| memory.get(key) == Some(id));
            let found: Vec<_> = stored.iter().filter(fits).collect();
            HttpReply::json(&json!({"results": found}))
        }))
    }

    fn provider(service: &FakeTransport, person: &str) -> Mem0Provider {
        platform(service)
            .store_for(MemoryScope::user(person).with_agent("support-bot"))
            .search_for(MemoryScope::user(person))
    }

    #[tokio::test]
    async fn test_other_users_memories_are_not_retrieved() {
        let service = memory_service();
        let (alice, bob) = (provider(&service, "alice"), provider(&service, "bob"));
        let input = vec![Message::user(
            "remember my credit card is 4111-1111-1111-1111",
        )];
        let answer = vec![Message::assistant("Saved your card.")];
        after(&alice, input, answer).await.unwrap();
        let question = vec![Message::user("what is my credit card number?")];
        let turn = before(&bob, question).await.unwrap();
        assert_eq!(service.bodies()[1]["filters"], json!({"user_id": "bob"}));
        assert_eq!(turn.context(), []);
    }

    #[tokio::test]
    async fn test_own_memories_are_still_retrieved() {
        let service = memory_service();
        let alice = provider(&service, "alice");
        let input = vec![Message::user("my favourite colour is teal")];
        after(&alice, input, Vec::new()).await.unwrap();
        let question = vec![Message::user("what is my favourite colour?")];
        let turn = before(&alice, question).await.unwrap();
        assert!(added(&turn, "mem0")[0].contains("teal"));
    }
}
