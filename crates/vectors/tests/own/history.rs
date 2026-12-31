//! What a history in a store gives back after several saves.

use std::time::{Duration, Instant, SystemTime};

use agent_framework_core::{Clock, HistoryStore, Session};
use agent_framework_types::Message;
use agent_framework_vectors::InMemoryStore;
use agent_framework_vectors::providers::VectorHistory;
use agent_framework_vectors::store::VectorStore;

/// A clock that does not go. It shows so many seconds after 1970.
struct Stopped(u64);

impl Clock for Stopped {
    fn now(&self) -> Instant {
        Instant::now()
    }

    fn wall(&self) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(self.0)
    }
}

/// Another process: it knows only what is in the store.
fn writer(store: &dyn VectorStore, seconds: u64) -> VectorHistory {
    let builder = VectorHistory::builder(store, "app").clock(Stopped(seconds));
    builder.build().unwrap()
}

fn session() -> Session {
    Session::with_id("s")
}

async fn texts(history: &VectorHistory) -> Vec<String> {
    let saved = history.messages(&session()).await.unwrap();
    saved.iter().map(Message::text).collect()
}

#[tokio::test]
async fn messages_with_empty_ids_are_different_messages() {
    let store = InMemoryStore::new();
    let history = writer(&store, 1);
    let turn = [
        Message::user("question").with_id(""),
        Message::assistant("answer").with_id(""),
    ];
    history.save(&session(), &turn).await.unwrap();
    assert_eq!(texts(&history).await, ["question", "answer"]);
    // Each one has an id of its own now, so what was loaded can be saved again.
    let loaded = history.messages(&session()).await.unwrap();
    assert!(
        loaded
            .iter()
            .all(|one| one.message_id.as_deref() != Some(""))
    );
    history.save(&session(), &loaded).await.unwrap();
    assert_eq!(history.messages(&session()).await.unwrap(), loaded);
}

#[tokio::test]
async fn one_id_for_several_messages_of_a_save_loses_none() {
    let store = InMemoryStore::new();
    let history = writer(&store, 1);
    let turn = [
        Message::assistant("call").with_id("same"),
        Message::assistant("answer").with_id("same"),
    ];
    for _ in 0..2 {
        history.save(&session(), &turn).await.unwrap();
        assert_eq!(history.messages(&session()).await.unwrap(), turn);
    }
}
