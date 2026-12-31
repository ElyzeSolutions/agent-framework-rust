//! The messages are in a store of the program. The state of the conversation has only the answers.

mod test_external_history_provider {
    use std::collections::BTreeSet;

    use agent_framework_agent::ChatAgent;
    use agent_framework_core::types::Message;
    use agent_framework_core::{ChatRequest, History};
    use agent_framework_durable::DurableAgent;
    use agent_framework_testkit::{FakeClient, Reply, say};
    use serde_json::json;

    use crate::history::texts;
    use crate::service::Store;
    use crate::town::{Town, answer_of, ask};

    fn open() -> (Town, Store) {
        let retell = |request: &ChatRequest| {
            let messages: Vec<Message> = request.messages.visible().cloned().collect();
            say(texts(&messages).join(","))
        };
        let model = FakeClient::new(std::iter::repeat_n(Reply::decide(retell), 5));
        let store = Store::new("redis");
        let agent = ChatAgent::builder(model)
            .name("Archivist")
            .provider(History::new(store.clone()))
            .build();
        let agent = DurableAgent::new(std::sync::Arc::new(agent.unwrap())).unwrap();
        let town = Town::open(|tasks| agent.register(tasks).unwrap());
        (town, store)
    }

    #[tokio::test]
    async fn test_agent_registration() {
        let (town, _) = open();
        assert_eq!(town.agent("Archivist").name(), "Archivist");
    }

    #[tokio::test]
    async fn test_history_from_the_external_store_reaches_the_model() {
        let (town, _) = open();
        let agent = town.agent("Archivist");
        let session = agent.create_session();
        ask(&agent, &session, "4417").await;
        assert_eq!(
            ask(&agent, &session, "What?").await.text(),
            "4417,4417,What?"
        );
    }

    #[tokio::test]
    async fn test_provider_is_keyed_by_the_stable_session_id() {
        let (town, store) = open();
        let agent = town.agent("Archivist");
        let session = agent.create_session();
        ask(&agent, &session, "12").await;
        ask(&agent, &session, "teal").await;
        let calls = store.calls.lock().unwrap().clone();
        let keys: BTreeSet<_> = calls
            .iter()
            .map(|call| call.split_once(' ').unwrap().1)
            .collect();
        let key = session.address().unwrap().unwrap().key;
        assert_eq!(keys.len(), 1, "{keys:?}");
        assert!(keys.first().unwrap().ends_with(&key), "{keys:?}");
        assert_eq!(store.texts(), ["12", "12", "teal", "12,12,teal"]);
    }

    #[tokio::test]
    async fn test_external_history_has_no_local_transcript_but_keeps_correlated_delivery() {
        let (town, _) = open();
        let agent = town.agent("Archivist");
        let session = agent.create_session();
        let mut done = BTreeSet::new();
        for text in ["nine", "weekday"] {
            let answer = ask(&agent, &session, text).await;
            let raw = town.raw(&session).await;
            assert_eq!(raw["data"]["conversationHistory"], json!([]));
            let receipts = raw["data"]["completionReceipts"].as_object().unwrap();
            let all: BTreeSet<String> = receipts.keys().cloned().collect();
            assert!(done.is_subset(&all), "a receipt is lost");
            let new: Vec<_> = all.difference(&done).collect();
            let [turn] = new[..] else {
                panic!("one new receipt: {new:?}");
            };
            let state = town.state(&session).await;
            assert_eq!(json!(answer_of(&state, turn)), json!(answer));
            done = all;
        }
        assert_eq!(done.len(), 2);
    }
}
