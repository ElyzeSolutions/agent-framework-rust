//! Collections, records and answers for the tests.

pub mod context;
pub mod odata;
pub mod server;
pub mod wire;

use agent_framework_azure_ai_search::{ApiVersion, AzureSearchStore, SearchConnection};
use agent_framework_core::embedding::{EmbeddingClient, EmbeddingOptions, Embeddings};
use agent_framework_transport::{BearerToken, BoxFuture};
use agent_framework_types::{Content, Error, JsonMap, Result};
use agent_framework_vectors::testing::{Answer, FakeService, Seen};
use agent_framework_vectors::{
    Collection, Definition, Field, FieldType, IndexKind, Search, SearchResult, UpsertOptions,
};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

pub type Table = Collection<JsonMap>;

/// The compiler cannot find the type of a bare `[]`.
pub const NONE: [JsonMap; 0] = [];
pub const PREVIEW: &str = "2026-08-01-preview";
pub const OPTIONS: &str = "azure_ai_search";

/// The fields of most tests, with a change of the first vector field.
pub fn definition_with(
    dimensions: usize,
    change: impl FnOnce(Field) -> Field,
) -> Result<Definition> {
    Definition::new([
        Field::key("key", FieldType::Text).stored_as("doc_id"),
        Field::data("body", FieldType::Text)
            .stored_as("content")
            .indexed()
            .full_text_indexed(),
        Field::data("price", FieldType::Integer)
            .indexed()
            .provider_option(OPTIONS, json!({ "sortable": true })),
        Field::data("active", FieldType::Bool).indexed(),
        Field::data("tags", FieldType::list_of(FieldType::Text)).indexed(),
        change(Field::vector("vector", dimensions).stored_as("embedding")),
        Field::vector("other", dimensions).index(IndexKind::Flat),
    ])
}

pub fn definition() -> Definition {
    definition_with(3, |field| field).unwrap()
}

/// The definition with these options of the first vector field.
pub fn vector_options(options: Value) -> Result<Definition> {
    definition_with(3, |field| field.provider_option(OPTIONS, options))
}

pub fn map(value: Value) -> JsonMap {
    serde_json::from_value(value).unwrap()
}

pub fn record(key: &str, changes: Value) -> JsonMap {
    let mut record = map(json!({
        "key": key,
        "body": "quoted 'text'",
        "price": 3,
        "active": true,
        "tags": ["x"],
        "vector": [1.0, 0.0, 0.0],
        "other": null,
    }));
    record.extend(map(changes));
    record
}

/// A document as the service gives it.
pub fn stored(key: &str) -> Value {
    json!({
        "doc_id": key,
        "content": "quoted 'text'",
        "price": 3,
        "active": true,
        "tags": ["x"],
        "embedding": [1.0, 0.0, 0.0],
        "other": null,
        "@search.score": 0.9,
    })
}

/// An answer to a search.
pub fn rows(documents: &[Value]) -> Answer {
    Answer::Json(200, json!({ "value": documents }))
}

/// A good answer to a write.
pub fn written(seen: &Seen) -> Answer {
    let actions = seen.body["value"].as_array().unwrap().iter();
    let results = actions.map(|action| {
        json!({ "key": action["doc_id"], "status": true, "errorMessage": null, "statusCode": 201 })
    });
    Answer::Json(200, json!({ "value": results.collect::<Vec<_>>() }))
}

/// A service that finds one document and writes everything.
pub fn service() -> FakeService {
    FakeService::new(|seen| {
        if seen.path.ends_with("search.index") {
            written(seen)
        } else {
            rows(&[stored("one")])
        }
    })
}

pub fn store(service: &FakeService) -> AzureSearchStore {
    AzureSearchStore::new(SearchConnection::over(service.clone()))
}

pub fn version(text: &str) -> ApiVersion {
    text.parse().unwrap()
}

/// A connection with a preview version.
pub fn preview(service: &FakeService) -> SearchConnection {
    SearchConnection::over(service.clone()).api_version(version(PREVIEW))
}

pub fn open(store: &AzureSearchStore, definition: Definition) -> Result<Table> {
    Collection::open(store, "test-index", definition)
}

/// The collection of most tests, with its service.
pub fn collection() -> (FakeService, Table) {
    let service = service();
    let table = open(&store(&service), definition()).unwrap();
    (service, table)
}

pub fn keep() -> UpsertOptions {
    UpsertOptions::keep_vectors()
}

pub fn vector() -> Search {
    Search::vector([1.0_f32, 0.0, 0.0])
}

pub async fn find(table: &Table, search: Search) -> Result<Vec<SearchResult<JsonMap>>> {
    table.search(search).await?.collect().await
}

/// The body of the last request.
pub fn last(service: &FakeService) -> Value {
    service.seen().last().unwrap().body.clone()
}

/// Gives a token and counts how often.
#[derive(Clone)]
pub struct Person {
    token: Arc<Mutex<String>>,
    asked: Arc<AtomicUsize>,
}

impl Person {
    pub fn new(token: &str) -> Self {
        Self {
            token: Arc::new(Mutex::new(token.to_owned())),
            asked: Arc::default(),
        }
    }

    pub fn change(&self, token: &str) {
        token.clone_into(&mut self.token.lock().unwrap());
    }

    pub fn asked(&self) -> usize {
        self.asked.load(Ordering::SeqCst)
    }
}

impl BearerToken for Person {
    fn token(&self) -> BoxFuture<'_, Result<Arc<str>, Box<dyn std::error::Error + Send + Sync>>> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        let token = Arc::from(self.token.lock().unwrap().as_str());
        Box::pin(async move { Ok(token) })
    }
}

/// The error with all its causes, as a log would show it.
pub fn log(error: &Error) -> String {
    format!("{error} {error:?}")
}

/// A text and the number of dimensions.
type Asked = (String, Option<usize>);

/// Gives one vector for each text, and keeps the texts with their dimensions.
#[derive(Clone)]
pub struct Embedder {
    vector: Arc<Mutex<Vec<f32>>>,
    asked: Arc<Mutex<Vec<Asked>>>,
}

impl Embedder {
    pub fn new(vector: &[f32]) -> Self {
        Self {
            vector: Arc::new(Mutex::new(vector.to_vec())),
            asked: Arc::default(),
        }
    }

    pub fn change(&self, vector: &[f32]) {
        *self.vector.lock().unwrap() = vector.to_vec();
    }

    pub fn asked(&self) -> Vec<Asked> {
        self.asked.lock().unwrap().clone()
    }
}

impl EmbeddingClient for Embedder {
    fn embed<'a>(
        &'a self,
        inputs: &'a [Content],
        options: &'a EmbeddingOptions,
    ) -> BoxFuture<'a, Result<Embeddings>> {
        let texts = inputs.iter().map(|input| {
            let text = input.as_text().unwrap().to_owned();
            (text, options.dimensions)
        });
        self.asked.lock().unwrap().extend(texts);
        let vector = self.vector.lock().unwrap().clone();
        let vectors = inputs.iter().map(|_| vector.clone()).collect();
        Box::pin(std::future::ready(Ok(vectors)))
    }
}
