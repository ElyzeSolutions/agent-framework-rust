//! The messages of conversations in a store.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use agent_framework_core::transcript::MessageList;
use agent_framework_core::{
    BoxFuture, Clock, CompactionStrategy, ContextProvider, HistoryStore, Session, Turn,
};
use agent_framework_types::{Content, ErrorKind, JsonMap, Message, Result};
use agent_framework_vectors::embedding::EmbeddingOptions;
use agent_framework_vectors::providers::{ContentsFormat, HistorySearch, VectorHistory};
use agent_framework_vectors::{
    Collection, Definition, Field, FieldType, InMemoryStore, List, Order,
};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use serde_json::{Value, json};
use tokio::time::timeout;

use crate::support::{FakeEmbedder, assert_error, object};

fn session() -> Session {
    Session::with_id("session")
}

fn two_dimensions() -> EmbeddingOptions {
    EmbeddingOptions::new().dimensions(2)
}

fn plain(store: &InMemoryStore) -> VectorHistory {
    VectorHistory::builder(store, "app").build().unwrap()
}

fn image() -> Content {
    Content::uri("https://example.com/image.png", Some("image/png")).unwrap()
}

fn with_image() -> Message {
    let mut message = Message::user("hello").with_id("first-id");
    message.contents.push(image());
    message
}

async fn texts(history: &VectorHistory, session: &Session) -> Vec<String> {
    let messages = history.messages(session).await.unwrap();
    messages.iter().map(Message::text).collect()
}

/// The records of the history, as another program sees them. Its fields are the ones of the Python version.
async fn records(store: &InMemoryStore, history: &VectorHistory) -> Vec<JsonMap> {
    let indexed = [
        "application_id",
        "tenant_id",
        "agent_id",
        "source_id",
        "session_id",
    ];
    let mut fields = vec![Field::key("id", FieldType::Text)];
    fields.extend(indexed.map(|name| Field::data(name, FieldType::Text).indexed()));
    fields.extend(["created_at", "modified_at"].map(|name| Field::data(name, FieldType::Integer)));
    fields.extend(["message", "contents"].map(|name| Field::data(name, FieldType::Text)));
    let definition = Definition::new(fields).unwrap();
    let collection = Collection::open(store, history.collection_name(), definition).unwrap();
    collection
        .list(List::new().order_by("created_at", Order::Ascending))
        .await
        .unwrap()
}

#[tokio::test]
async fn test_vector_store_history_provider_round_trips_and_idempotently_replays_messages() {
    let embedder = FakeEmbedder::new();
    let options = two_dimensions().model("embedding-model");
    let history = VectorHistory::builder(&InMemoryStore::new(), "app")
        .tenant("tenant")
        .agent("agent")
        .collection("history_embeddings")
        .embedder(embedder.clone(), options.clone())
        .build()
        .unwrap();
    let messages = [with_image(), Message::assistant("hi").with_id("second-id")];

    history.save(&session(), &messages).await.unwrap();
    let embedded: Vec<Value> = embedder
        .texts()
        .iter()
        .map(|text| serde_json::from_str(text).unwrap())
        .collect();
    let expected = [
        json!([
            {"type": "text", "text": "hello", "additional_properties": {}},
            {
                "type": "uri",
                "uri": "https://example.com/image.png",
                "media_type": "image/png",
                "additional_properties": {},
            },
        ]),
        json!([{"type": "text", "text": "hi", "additional_properties": {}}]),
    ];
    assert_eq!(embedded, expected);
    assert_eq!(embedder.options(), options);
    assert_eq!(history.messages(&session()).await.unwrap(), messages);

    history.save(&session(), &messages).await.unwrap();
    assert_eq!(history.messages(&session()).await.unwrap(), messages);
    history.clear(&session()).await.unwrap();
    assert_eq!(history.messages(&session()).await.unwrap(), []);
}

/// Python writes the new id into the message of the caller. Here a store gets messages that it cannot change, so a caller that wants to
/// send a message again gives it an id.
#[tokio::test]
async fn test_vector_store_history_provider_preserves_repeated_turns_and_concurrent_replays() {
    let store = InMemoryStore::new();
    let (history, replica) = (plain(&store), plain(&store));
    let session = &session();
    history
        .save(session, &[Message::user("yes")])
        .await
        .unwrap();
    history
        .save(session, &[Message::user("yes")])
        .await
        .unwrap();
    assert_eq!(texts(&history, session).await, ["yes", "yes"]);

    let stored = history.messages(session).await.unwrap();
    assert!(stored[0].message_id.is_some());
    assert_ne!(stored[0].message_id, stored[1].message_id);
    let both = futures_util::future::join(
        history.save(session, &stored),
        replica.save(session, &stored),
    );
    let (first, second) = timeout(Duration::from_secs(10), both).await.unwrap();
    first.unwrap();
    second.unwrap();
    assert_eq!(history.messages(session).await.unwrap(), stored);
}

/// Its time is 100, 200, 300 nanoseconds.
#[derive(Clone, Default)]
struct Steps(Arc<AtomicU64>);

impl Clock for Steps {
    fn now(&self) -> Instant {
        Instant::now()
    }

    fn wall(&self) -> SystemTime {
        let step = self.0.fetch_add(100, Ordering::SeqCst) + 100;
        SystemTime::UNIX_EPOCH + Duration::from_nanos(step)
    }
}

#[tokio::test]
async fn test_vector_store_history_provider_preserves_created_at_on_reconstructed_retry() {
    let store = InMemoryStore::new();
    let builder = VectorHistory::builder(&store, "app").clock(Steps::default());
    let history = builder.build().unwrap();
    for (id, text) in [
        ("first-id", "first"),
        ("second-id", "second"),
        ("first-id", "first retry"),
    ] {
        history
            .save(&session(), &[Message::user(text).with_id(id)])
            .await
            .unwrap();
    }
    let times = records(&store, &history).await;
    let times: Vec<_> = times
        .iter()
        .map(|record| {
            (
                record["created_at"].as_i64(),
                record["modified_at"].as_i64(),
            )
        })
        .collect();
    assert_eq!(times, [(Some(100), Some(300)), (Some(200), Some(200))]);
    assert_eq!(texts(&history, &session()).await, ["first retry", "second"]);
}

#[tokio::test]
async fn test_vector_store_history_provider_isolates_every_scope_dimension() {
    let store = InMemoryStore::new();
    let open = |[id, application, tenant, agent]: [&str; 4]| {
        VectorHistory::builder(&store, application)
            .id(id)
            .tenant(tenant)
            .agent(agent)
            .collection("shared_history_embeddings")
            .embedder(FakeEmbedder::new(), two_dimensions())
            .build()
            .unwrap()
    };
    let history = open(["history", "app", "tenant", "agent"]);
    history
        .save(&session(), &[Message::user("visible")])
        .await
        .unwrap();
    let others = [
        open(["other-history", "app", "tenant", "agent"]),
        open(["history", "other-app", "tenant", "agent"]),
        open(["history", "app", "other-tenant", "agent"]),
        open(["history", "app", "tenant", "other-agent"]),
    ];
    for (index, other) in others.iter().enumerate() {
        let secret = Message::user(format!("secret-{index}"));
        other.save(&session(), &[secret]).await.unwrap();
    }
    assert_eq!(texts(&history, &session()).await, ["visible"]);
    for (index, other) in others.iter().enumerate() {
        assert_eq!(texts(other, &session()).await, [format!("secret-{index}")]);
    }
    let other = Session::with_id("other-session");
    assert_eq!(texts(&history, &other).await, [""; 0]);
}

#[tokio::test]
async fn test_vector_store_history_provider_works_without_embeddings() {
    let store = InMemoryStore::new();
    let history = plain(&store);
    history
        .save(&session(), &[Message::user("plain history")])
        .await
        .unwrap();
    assert_eq!(texts(&history, &session()).await, ["plain history"]);
    // These fields have no vector. Another definition would be an error.
    assert_eq!(records(&store, &history).await.len(), 1);
}

#[test]
fn test_vector_store_history_provider_derives_default_collection_name_from_schema() {
    let store = InMemoryStore::new();
    let name = |format| {
        let history = VectorHistory::builder(&store, "app")
            .format(format)
            .build()
            .unwrap();
        history.collection_name().to_owned()
    };
    // The names of the Python version, so both find the same history.
    let expected = "agent_framework_history_v1_json_no_vectors";
    assert_eq!(name(ContentsFormat::Json), expected);
    let expected = "agent_framework_history_v1_msgpack_no_vectors";
    assert_eq!(name(ContentsFormat::MessagePack), expected);
}

/// Reads the part of `MessagePack` that a content has.
fn unpack(bytes: &mut impl Iterator<Item = u8>) -> Value {
    let first = bytes.next().unwrap();
    let mut size = |count: usize| {
        let bytes = bytes.by_ref().take(count);
        bytes.fold(0_usize, |size, byte| size << 8 | usize::from(byte))
    };
    let (kind, length) = match first {
        0x80..=0x8f => ('m', usize::from(first & 0x0f)),
        0x90..=0x9f => ('a', usize::from(first & 0x0f)),
        0xa0..=0xbf => ('t', usize::from(first & 0x1f)),
        0xd9 => ('t', size(1)),
        0xda => ('t', size(2)),
        other => panic!("{other:#x} is not in this test"),
    };
    match kind {
        'm' => {
            let entry = |_| (unpack(bytes).as_str().unwrap().to_owned(), unpack(bytes));
            Value::Object((0..length).map(entry).collect())
        }
        'a' => (0..length).map(|_| unpack(bytes)).collect(),
        _ => json!(String::from_utf8(bytes.take(length).collect()).unwrap()),
    }
}

#[tokio::test]
async fn test_vector_store_history_provider_supports_msgpack_contents() {
    let store = InMemoryStore::new();
    let builder = VectorHistory::builder(&store, "app").format(ContentsFormat::MessagePack);
    let history = builder.build().unwrap();
    let message = with_image();
    history
        .save(&session(), std::slice::from_ref(&message))
        .await
        .unwrap();
    let records = records(&store, &history).await;
    let packed = BASE64_STANDARD
        .decode(records[0]["contents"].as_str().unwrap())
        .unwrap();
    let contents = unpack(&mut packed.into_iter());
    assert_eq!(contents, serde_json::to_value(&message.contents).unwrap());
    assert_eq!(history.messages(&session()).await.unwrap(), [message]);
}

struct KeepLast;

impl CompactionStrategy for KeepLast {
    fn name(&self) -> &'static str {
        "keep_last"
    }

    fn compact<'a>(&'a self, messages: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            while messages.len() > 1 {
                messages.remove(0);
            }
            Ok(true)
        })
    }
}

#[tokio::test]
async fn test_vector_store_history_provider_compacts_loaded_context_but_searches_full_history() {
    let store = InMemoryStore::new();
    let open = |id: &str| {
        VectorHistory::builder(&store, "app")
            .id(id)
            .collection("searchable_history")
            .embedder(FakeEmbedder::new(), two_dimensions())
    };
    let history = open("history").compaction(KeepLast).build().unwrap();
    let messages = [
        Message::user("old visible detail"),
        Message::assistant("recent visible detail"),
    ];
    history.save(&session(), &messages).await.unwrap();
    let other = open("other-history").build().unwrap();
    other
        .save(&session(), &[Message::user("other source secret")])
        .await
        .unwrap();

    let mut turn = Turn::default();
    turn.session = session();
    let search = HistorySearch::new(&history).unwrap();
    search.before_run(&mut turn).await.unwrap();

    let loaded = history.load(&session()).await.unwrap();
    let loaded: Vec<_> = loaded.iter().map(Message::text).collect();
    assert_eq!(loaded, ["recent visible detail"]);
    assert_eq!(turn.instructions.len(), 1);
    let [tool] = &turn.tools[..] else {
        panic!("there is one tool");
    };
    assert_eq!(tool.name(), "search_history");
    let found = tool
        .invoke(object(json!({"query": "visible detail"})), <_>::default())
        .await;
    let found: Vec<_> = found
        .unwrap()
        .iter()
        .map(|content| content.as_text().unwrap().to_owned())
        .collect();
    let found = found.join("\n");
    assert!(found.contains("old visible detail"), "{found}");
    assert!(found.contains("recent visible detail"), "{found}");
    assert!(!found.contains("other source secret"), "{found}");
}

#[test]
fn test_vector_store_history_provider_validates_configuration() {
    let store = InMemoryStore::new();
    let app = || VectorHistory::builder(&store, "app");
    let embedder = FakeEmbedder::new;
    let cases = [
        (VectorHistory::builder(&store, ""), "application_id"),
        (
            app().embedder(embedder(), EmbeddingOptions::new()),
            "need the number of dimensions",
        ),
        (
            app().embedder(embedder(), EmbeddingOptions::new().dimensions(0)),
            "greater than zero",
        ),
        (
            app().embedder(embedder(), two_dimensions()),
            "collection_name",
        ),
        (app().collection(""), "collection_name"),
        (app().tenant(""), "tenant_id"),
    ];
    for (builder, message) in cases {
        assert_error(builder.build(), ErrorKind::InvalidValue, message);
    }
}
