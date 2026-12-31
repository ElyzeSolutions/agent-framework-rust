//! Persistence across multiple saves.

use agent_framework_core::{HistoryStore, Session};
use agent_framework_types::Message;
use agent_framework_vectors::InMemoryStore;
use agent_framework_vectors::providers::VectorHistory;

#[tokio::test]
#[ignore = "finding 4"]
async fn empty_message_ids_do_not_collapse_a_turn() {
    let store = InMemoryStore::new();
    let history = VectorHistory::builder(&store, "app").build().unwrap();
    let session = Session::with_id("s");
    let turn = [
        Message::user("question").with_id(""),
        Message::assistant("answer").with_id(""),
    ];
    history.save(&session, &turn).await.unwrap();
    let saved = history.messages(&session).await.unwrap();
    assert_eq!(
        saved.iter().map(Message::text).collect::<Vec<_>>(),
        ["question", "answer"]
    );
}

#[tokio::test]
#[ignore = "finding 5"]
async fn a_later_save_on_the_same_clock_tick_follows_the_whole_first_turn() {
    use agent_framework_core::Clock;
    use std::time::{Instant, SystemTime};

    struct Fixed;
    impl Clock for Fixed {
        fn now(&self) -> Instant {
            Instant::now()
        }

        fn wall(&self) -> SystemTime {
            SystemTime::UNIX_EPOCH
        }
    }

    let store = InMemoryStore::new();
    let session = Session::with_id("s");
    let writer = || {
        VectorHistory::builder(&store, "app")
            .clock(Fixed)
            .build()
            .unwrap()
    };
    let first = [Message::user("question"), Message::assistant("answer")];
    writer().save(&session, &first).await.unwrap();
    writer()
        .save(&session, &[Message::user("next")])
        .await
        .unwrap();
    let saved = writer().messages(&session).await.unwrap();
    assert_eq!(
        saved.iter().map(Message::text).collect::<Vec<_>>(),
        ["question", "answer", "next"]
    );
}

#[tokio::test]
#[ignore = "finding 9"]
async fn vector_history_never_accepts_a_message_it_cannot_read_again() {
    let store = InMemoryStore::new();
    let history = VectorHistory::builder(&store, "app").build().unwrap();
    let session = Session::with_id("s");
    let first = Message::user("question").with_id("1");
    history
        .save(&session, std::slice::from_ref(&first))
        .await
        .unwrap();

    let mut tree = serde_json::Value::Null;
    for _ in 0..130 {
        tree = serde_json::Value::Array(vec![tree]);
    }
    let reply = Message::assistant("answer")
        .with_id("2")
        .with_property("tree", tree);
    let mut expected = vec![first];
    if history
        .save(&session, std::slice::from_ref(&reply))
        .await
        .is_ok()
    {
        expected.push(reply);
    }
    assert_eq!(history.messages(&session).await.unwrap(), expected);
}
