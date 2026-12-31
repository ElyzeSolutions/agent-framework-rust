//! The definition, the records and the databases of the tests.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::embedding::{Embedding, EmbeddingClient, EmbeddingOptions, Embeddings};
use agent_framework_core::{BoxFuture, Environment};
use agent_framework_duckdb::{DuckDbStore, DuckDbStoreBuilder};
use agent_framework_sql::testing::FakeDatabase;
use agent_framework_types::{Content, JsonMap, Result};
use agent_framework_vectors::{
    Collection, Definition, Field, FieldType, Key, Search, SearchResult, UpsertOptions,
};
use serde_json::{Value, json};
use uuid::Uuid;

/// A folder that goes away at the end of the test.
pub struct Folder(PathBuf);

impl Folder {
    pub fn new() -> Self {
        let path = std::env::temp_dir().join(format!("af-duckdb-{}", Uuid::new_v4().simple()));
        std::fs::create_dir(&path).unwrap();
        // The folder of the process has its real name, and a test compares them.
        Self(path.canonicalize().unwrap())
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    /// A store with this file. It opens with the library of `DuckDB`.
    pub fn store(&self, name: &str) -> DuckDbStore {
        self.builder(name).build().unwrap()
    }

    pub fn builder(&self, name: &str) -> DuckDbStoreBuilder {
        start().connection_string(self.path(name).to_str().unwrap())
    }

    /// Makes this folder the current one. The process has only one, so the tests with it wait for each other.
    pub fn enter(&self) -> Entered {
        static ONE: Mutex<()> = Mutex::new(());
        let turn = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        let before = std::env::current_dir().unwrap();
        std::env::set_current_dir(&self.0).unwrap();
        Entered {
            before,
            _turn: turn,
        }
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub struct Entered {
    before: PathBuf,
    _turn: MutexGuard<'static, ()>,
}

impl Drop for Entered {
    fn drop(&mut self) {
        std::env::set_current_dir(&self.before).unwrap();
    }
}

/// A builder that does not see the variables of the process.
pub fn start() -> DuckDbStoreBuilder {
    DuckDbStore::builder().environment(Environment::empty())
}

/// Runs statements in the file without the store.
#[cfg(feature = "driver")]
pub fn execute(path: &Path, text: &str) {
    let database = duckdb::Connection::open(path).unwrap();
    database.execute_batch(text).unwrap();
}

#[cfg(not(feature = "driver"))]
pub fn execute(_: &Path, _: &str) {
    panic!("needs the feature `driver`");
}

pub fn definition() -> Definition {
    let fields = [
        Field::key("id", FieldType::Text).stored_as("record \"id\""),
        Field::data("text", FieldType::Text).stored_as("body \"text\""),
        Field::data("priority", FieldType::Integer),
        Field::data("active", FieldType::Bool),
        Field::data("tags", FieldType::list_of(FieldType::Json)),
        Field::vector("embedding", 3).stored_as("dense vector"),
    ];
    Definition::new(fields).unwrap().named("documents")
}

pub fn record(id: &str, changes: Value) -> Value {
    let mut record = json!({
        "id": id,
        "text": "DuckDB stores vectors",
        "priority": 1,
        "active": true,
        "tags": ["example", true],
        "embedding": [1.0, 0.0, 0.0],
    });
    record.as_object_mut().unwrap().extend(object(changes));
    record
}

pub fn object(value: Value) -> JsonMap {
    let Value::Object(map) = value else {
        panic!("{value} is not an object");
    };
    map
}

/// A definition with a text as its key and these fields.
pub fn small(name: &str, fields: impl IntoIterator<Item = Field>) -> Definition {
    let mut all = vec![Field::key("id", FieldType::Text)];
    all.extend(fields);
    Definition::new(all).unwrap().named(name)
}

pub fn open(store: &DuckDbStore, definition: Definition) -> Collection<Value> {
    Collection::open(store, None, definition).unwrap()
}

/// Opens a collection, and makes its table.
pub async fn create(store: &DuckDbStore, definition: Definition) -> Collection<Value> {
    let collection = open(store, definition);
    collection.ensure_exists().await.unwrap();
    collection
}

/// The documents of a database that only remembers its statements.
pub fn documents(database: &FakeDatabase) -> Collection<Value> {
    let builder = DuckDbStore::builder().database(Arc::new(database.clone()));
    open(&builder.build().unwrap(), definition())
}

pub async fn write(collection: &Collection<Value>, records: &[Value]) -> Result<Vec<Key>> {
    let options = UpsertOptions::keep_vectors();
    collection.upsert_with(records, &options).await
}

pub async fn found(collection: &Collection<Value>, search: Search) -> Vec<SearchResult<Value>> {
    let results = collection.search(search).await.unwrap();
    results.collect().await.unwrap()
}

pub fn ids<'a>(records: impl IntoIterator<Item = &'a Value>) -> Vec<&'a str> {
    let ids = records.into_iter().map(|record| record["id"].as_str());
    ids.map(Option::unwrap).collect()
}

/// A text and the number of dimensions that the store asked for.
pub type Call = (String, Option<usize>);

/// Gives each text the vector `[1, 0, 0]`, and keeps the calls.
#[derive(Clone, Default)]
pub struct Embedder(pub Arc<Mutex<Vec<Call>>>);

impl EmbeddingClient for Embedder {
    fn embed<'a>(
        &'a self,
        inputs: &'a [Content],
        options: &'a EmbeddingOptions,
    ) -> BoxFuture<'a, Result<Embeddings>> {
        for input in inputs {
            let call = (input.as_text().unwrap().to_owned(), options.dimensions);
            self.0.lock().unwrap().push(call);
        }
        let answers = inputs.iter().map(|_| Embedding::new([1.0_f32, 0.0, 0.0]));
        Box::pin(std::future::ready(Ok(answers.collect())))
    }
}
