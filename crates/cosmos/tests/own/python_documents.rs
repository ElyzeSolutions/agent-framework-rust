//! The documents of the Python version, and the ones for it.

use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use agent_framework_core::types::Message;
use agent_framework_core::{Clock, HistoryStore, Session};
use agent_framework_cosmos::CosmosHistory;
use serde_json::{Value, json};

use crate::support::Fake;

struct Fixed(u64);

impl Clock for Fixed {
    fn now(&self) -> Instant {
        Instant::now()
    }

    fn wall(&self) -> SystemTime {
        UNIX_EPOCH + Duration::from_nanos(self.0)
    }
}

const NOW: u64 = 1_766_000_000_000_000_123;

fn store(fake: &Fake) -> CosmosHistory {
    let builder = CosmosHistory::builder().clock(Arc::new(Fixed(NOW)));
    builder.in_container(fake.history_table()).build().unwrap()
}

/// One save of the Python version: neighbours in its `sort_key`, which the service keeps as equal numbers.
fn python_saves(fake: &Fake, start: i64, texts: &[&str]) {
    for (index, text) in (0..).zip(texts) {
        let role = if index % 2 == 0 { "user" } else { "assistant" };
        let document = json!({
            "id": format!("{start}-{index}"),
            "session_id": "s1",
            "sort_key": start + index,
            "source_id": "azure_cosmos_history",
            "message": {
                "type": "message",
                "role": role,
                "contents": [{ "type": "text", "text": text }],
                "additional_properties": {},
            },
        });
        fake.put("history", document);
    }
}

#[tokio::test]
async fn goes_on_with_a_conversation_of_the_python_version() {
    let fake = Fake::new();
    let store = store(&fake);
    let session = Session::with_id("s1");
    python_saves(&fake, 1_765_000_000_000_000_000, &["A", "B", "C", "D"]);
    let mut messages = store.load(&session).await.unwrap();
    assert_eq!(messages.len(), 4);

    messages.push(Message::user("E"));
    store.save(&session, &messages).await.unwrap();

    assert_eq!(store.load(&session).await.unwrap(), messages);
    assert_eq!(fake.documents("history").len(), 5);
}

#[tokio::test]
async fn writes_the_five_fields_of_the_python_version_with_exact_numbers() {
    let fake = Fake::new();
    let store = store(&fake);
    let session = Session::with_id("s1");
    // Its clock is ahead of ours.
    python_saves(&fake, 1_766_000_000_000_500_000, &["A"]);
    store
        .save(&session, &["B".into(), "C".into()])
        .await
        .unwrap();

    let documents = fake.documents("history");
    let mut last = 0;
    for (document, sent) in documents
        .iter()
        .skip(1)
        .zip(fake.batches()[0].operations("Create"))
    {
        let mut names: Vec<_> = document.as_object().unwrap().keys().collect();
        names.sort_unstable();
        assert_eq!(
            names,
            ["id", "message", "session_id", "sort_key", "source_id"]
        );
        assert_eq!(document["message"]["type"], "message");
        assert_eq!(document["id"].as_str().unwrap().len(), 32);
        let key = document["sort_key"].as_i64().unwrap();
        assert_eq!(
            Some(key),
            sent["sort_key"].as_i64(),
            "the service keeps it exactly"
        );
        assert!(key > last && key > 1_766_000_000_000_500_000);
        last = key;
    }
    let messages = store.load(&session).await.unwrap();
    assert_eq!(
        messages.iter().map(Message::text).collect::<Vec<_>>(),
        ["A", "B", "C"]
    );
}

#[tokio::test]
async fn one_damaged_document_does_not_close_a_conversation() {
    let fake = Fake::new();
    let store = store(&fake);
    let session = Session::with_id("s1");
    store.save(&session, &["A".into()]).await.unwrap();
    for (id, message) in [("x", json!({ "contents": [] })), ("y", Value::Null)] {
        fake.put(
            "history",
            json!({
                "id": id, "session_id": "s1", "sort_key": 1.767e18, "source_id": "azure_cosmos_history",
                "message": message,
            }),
        );
    }
    store.save(&session, &["B".into()]).await.unwrap();
    let messages = store.load(&session).await.unwrap();
    assert_eq!(messages, [Message::user("A"), Message::user("B")]);
}
