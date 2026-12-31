//! Collections and records for the tests of the vector store.

use std::sync::{Arc, Mutex};

use agent_framework_core::BoxFuture;
use agent_framework_core::embedding::{EmbeddingClient, EmbeddingOptions, Embeddings};
use agent_framework_redis::redis::aio::MultiplexedConnection;
use agent_framework_redis::redis::{Client, Cmd, FromRedisValue, Value as RedisValue, cmd};
use agent_framework_redis::{RedisConnection, RedisSettings, RedisStore, Storage};
use agent_framework_types::{Content, JsonMap, Result};
use agent_framework_vectors::{
    Collection, Definition, Element, Field, FieldType, IndexKind, Metric, UpsertOptions,
};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::support::Fake;

pub type Table = Collection<JsonMap>;

pub const STORAGES: [Storage; 2] = [Storage::Hash, Storage::Json];

/// The fields of the most tests, with these settings for the vectors.
pub fn definition_with(dimensions: usize, metric: Metric, index: IndexKind) -> Definition {
    let text = FieldType::Text;
    let fields = [
        Field::key("id", text.clone()).stored_as("record_id"),
        Field::data("text", text.clone())
            .stored_as("content")
            .indexed(),
        Field::data("number", FieldType::Float).indexed(),
        Field::data("enabled", FieldType::Bool).indexed(),
        Field::data("tags", FieldType::list_of(text)).indexed(),
        Field::data("payload", FieldType::Json),
        Field::vector("vector", dimensions)
            .stored_as("embedding")
            .index(index.clone())
            .metric(metric),
        Field::vector("other_vector", dimensions)
            .element(Element::Float64)
            .index(index)
            .metric(Metric::EuclideanSquaredDistance),
    ];
    Definition::new(fields).unwrap()
}

pub fn sized(dimensions: usize) -> Definition {
    definition_with(dimensions, Metric::Default, IndexKind::Flat)
}

pub fn definition() -> Definition {
    sized(2)
}

pub fn map(value: Value) -> JsonMap {
    serde_json::from_value(value).unwrap()
}

pub fn record(key: &str, changes: Value) -> JsonMap {
    let mut record = map(json!({
        "id": key,
        "text": "Hello, world*",
        "number": 1.5,
        "enabled": true,
        "tags": ["red", "blue"],
        "payload": { "nested": [true, null, 1] },
        "vector": [1.0, 0.0],
        "other_vector": [0.0, 1.0],
    }));
    record.extend(map(changes));
    record
}

pub fn one() -> JsonMap {
    record("one", json!({}))
}

/// The record without its vectors.
pub fn plain(mut record: JsonMap) -> JsonMap {
    record.retain(|name, _| !name.ends_with("vector"));
    record
}

pub fn keep() -> UpsertOptions {
    UpsertOptions::keep_vectors()
}

pub fn ids(records: &[JsonMap]) -> Vec<&str> {
    let ids = records.iter().map(|record| record["id"].as_str().unwrap());
    ids.collect()
}

pub fn store(fake: &Fake, storage: Storage) -> RedisStore {
    RedisStore::new(fake.connection()).unwrap().storage(storage)
}

/// The collection `unit` with its index, and a server that has forgotten the commands so far.
pub async fn ready(storage: Storage) -> (Fake, Table) {
    let fake = Fake::new().await;
    let table = Table::open(&store(&fake, storage), "unit", definition()).unwrap();
    table.ensure_exists().await.unwrap();
    fake.forget_commands();
    (fake, table)
}

/// Where the server keeps the record with this key.
pub fn place(key: &str) -> String {
    format!("af:vector:64656661756c74:data:756e6974:{key}")
}

/// The part after the name of the index in the last command with this name.
pub fn last(fake: &Fake, name: &str) -> Vec<Vec<u8>> {
    let mut command = fake.commands(name).pop().unwrap();
    command.drain(..2);
    command
}

/// The query of the last search.
pub fn query(fake: &Fake) -> String {
    String::from_utf8(last(fake, "FT.SEARCH").remove(0)).unwrap()
}

/// The values next to a query.
pub fn params(command: &[Vec<u8>]) -> Vec<(String, Vec<u8>)> {
    let Some(place) = command.iter().position(|word| word == b"PARAMS") else {
        return Vec::new();
    };
    let count: usize = String::from_utf8(command[place + 1].clone())
        .unwrap()
        .parse()
        .unwrap();
    let (pairs, _) = command[place + 2..place + 2 + count].as_chunks::<2>();
    let pairs = pairs.iter();
    let pairs =
        pairs.map(|[name, value]| (String::from_utf8(name.clone()).unwrap(), value.clone()));
    pairs.collect()
}

type Calls = Arc<Mutex<Vec<(Vec<Content>, EmbeddingOptions)>>>;

/// An embedding client that gives these vectors, again and again, and keeps what it gets.
#[derive(Clone)]
pub struct Embedder {
    vectors: Vec<Vec<f32>>,
    calls: Calls,
}

impl Embedder {
    /// The same vector for each text.
    pub fn new(vector: impl Into<Vec<f32>>) -> Self {
        Self::each([vector.into()])
    }

    pub fn each(vectors: impl Into<Vec<Vec<f32>>>) -> Self {
        Self {
            vectors: vectors.into(),
            calls: Calls::default(),
        }
    }

    /// The calls since the last question.
    pub fn calls(&self) -> Vec<(Vec<Content>, EmbeddingOptions)> {
        std::mem::take(&mut *self.calls.lock().unwrap())
    }
}

impl EmbeddingClient for Embedder {
    fn embed<'a>(
        &'a self,
        inputs: &'a [Content],
        options: &'a EmbeddingOptions,
    ) -> BoxFuture<'a, Result<Embeddings>> {
        let call = (inputs.to_vec(), options.clone());
        self.calls.lock().unwrap().push(call);
        let vectors = self.vectors.iter().cycle().take(inputs.len());
        let vectors = vectors.cloned().collect();
        Box::pin(async move { Ok(vectors) })
    }
}

/// The server of a `live` test: a real one when `REDIS_VECTOR_TEST_URL` has its address, or the one of the tests.
pub struct Live {
    pub store: RedisStore,
    raw: MultiplexedConnection,
    /// It lives as long as the test.
    _fake: Option<Fake>,
}

impl Live {
    pub async fn new(storage: Storage) -> Self {
        let real = std::env::var("REDIS_VECTOR_TEST_URL").ok();
        let fake = if real.is_some() {
            None
        } else {
            Some(Fake::new().await)
        };
        let url = real.unwrap_or_else(|| fake.as_ref().unwrap().url());
        let connection = RedisConnection::new(&RedisSettings::new().url(url.as_str())).unwrap();
        let namespace = format!("af-test-{}", Uuid::new_v4().simple());
        let store = RedisStore::new(connection).unwrap();
        let client = Client::open(url).unwrap();
        Self {
            store: store.namespace(&namespace).unwrap().storage(storage),
            raw: client.get_multiplexed_async_connection().await.unwrap(),
            _fake: fake,
        }
    }

    pub fn open(&self, name: &str, definition: Definition) -> Table {
        Table::open(&self.store, name, definition).unwrap()
    }

    /// A collection with its index.
    pub async fn made(&self, name: &str, definition: Definition) -> Table {
        let table = self.open(name, definition);
        table.ensure_exists().await.unwrap();
        table
    }

    /// Asks the server without the store.
    pub async fn raw<T: FromRedisValue>(&self, command: &Cmd) -> T {
        command.query_async(&mut self.raw.clone()).await.unwrap()
    }

    /// The bytes that the server keeps for a key.
    pub async fn dump(&self, key: &str) -> Option<Vec<u8>> {
        self.raw(cmd("DUMP").arg(key)).await
    }

    pub async fn forget(&self, key: &str) {
        let _: RedisValue = self.raw(cmd("DEL").arg(key)).await;
    }

    /// Deletes the collections of the test. A real server would keep them.
    pub async fn clean(self) {
        use agent_framework_vectors::store::VectorStore;

        let options = JsonMap::new();
        for name in self.store.list_collections(&options).await.unwrap() {
            let deleted = self.store.delete_collection(&name, &options).await;
            deleted.unwrap();
        }
    }
}
