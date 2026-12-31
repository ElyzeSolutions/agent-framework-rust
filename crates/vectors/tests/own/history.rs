//! What a history in a store gives back after several saves.

use std::time::{Duration, Instant, SystemTime};

use agent_framework_core::{Clock, HistoryStore, Session};
use agent_framework_testkit::{
    HistorySweep, SweptPlace, check_forgotten_calls, check_history_rule,
};
use agent_framework_types::Message;
use agent_framework_vectors::InMemoryStore;
use agent_framework_vectors::providers::{ContentsFormat, VectorHistory};
use agent_framework_vectors::store::VectorStore;

use crate::faulty::{Fault, FaultyStore};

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
async fn a_history_gives_back_what_it_accepts() {
    for format in [ContentsFormat::Json, ContentsFormat::MessagePack] {
        let store = InMemoryStore::new();
        let open = || {
            let builder = VectorHistory::builder(&store, "app").format(format);
            builder.clock(Stopped(0)).build().unwrap()
        };
        check_history_rule(open, session()).await;
    }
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

#[tokio::test]
async fn a_later_save_comes_after_all_messages_whatever_the_clock_says() {
    // The second store cannot order its records.
    let plain = FaultyStore::new(InMemoryStore::new(), Fault::OrderRefused);
    let ordered = InMemoryStore::new();
    let stores: [&dyn VectorStore; 2] = [&ordered, &plain];
    for store in stores {
        let one = writer(store, 5);
        let mut expected = Vec::new();
        // The same tick, the same writer again, and a clock that is behind.
        let writers = [&one, &writer(store, 5), &one, &writer(store, 3), &one];
        for (number, writer) in writers.into_iter().enumerate() {
            let turn = [format!("question {number}"), format!("answer {number}")];
            let messages = [
                Message::user(turn[0].as_str()),
                Message::assistant(turn[1].as_str()),
            ];
            writer.save(&session(), &messages).await.unwrap();
            expected.extend(turn);
            assert_eq!(texts(&one).await, expected);
        }
    }
}

#[tokio::test]
async fn saves_of_one_history_at_the_same_time_do_not_mix() {
    let store = InMemoryStore::new();
    let history = writer(&store, 1);
    let save = |number: usize| {
        let history = history.clone();
        async move {
            let turn = [
                Message::user(format!("{number}")),
                Message::assistant(format!("{number}")),
            ];
            history.save(&session(), &turn).await.unwrap();
        }
    };
    futures_util::future::join_all((0..20).map(save)).await;
    let texts = texts(&history).await;
    assert_eq!(texts.len(), 40);
    for pair in texts.chunks(2) {
        assert_eq!(pair[0], pair[1]);
    }
}

/// Not each store writes the records of one save in one step.
fn in_parts() -> SweptPlace {
    let store = FaultyStore::new(InMemoryStore::new(), Fault::InParts);
    let troubles = store.troubles.clone();
    SweptPlace::new(&troubles, move || writer(&store, 1))
}

#[tokio::test]
async fn each_request_is_valid_after_a_save_that_ended_in_the_middle() {
    HistorySweep::new(async || in_parts()).check().await;
    check_forgotten_calls(async || in_parts()).await;
}
