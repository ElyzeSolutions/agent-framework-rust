//! Collections and records for the tests of the store for Azure `DocumentDB`.

use agent_framework_documentdb::DocumentDbStore;
use agent_framework_types::{JsonMap, Result};
use agent_framework_vectors::store::SearchResult;
use agent_framework_vectors::{
    Collection, Definition, Field, FieldType, IndexKind, Metric, Search, UpsertOptions,
};
use mongodb::bson::{Bson, Document};
use serde_json::{Value, json};

use crate::support::Fake;

pub type Table = Collection<JsonMap>;

/// The parts that a test changes.
pub struct Fields {
    pub key: Field,
    pub dimensions: usize,
    pub index: IndexKind,
    pub metric: Metric,
    pub options: Value,
    pub second_vector: bool,
}

impl Default for Fields {
    fn default() -> Self {
        Self {
            key: Field::key("id", FieldType::Text),
            dimensions: 3,
            index: IndexKind::IvfFlat,
            metric: Metric::Default,
            options: Value::Null,
            second_vector: false,
        }
    }
}

impl Fields {
    pub fn numbers() -> Self {
        Self {
            key: Field::key("id", FieldType::Integer),
            ..Self::default()
        }
    }

    pub fn index(index: IndexKind) -> Self {
        Self {
            index,
            ..Self::default()
        }
    }

    pub fn build(self) -> Result<Definition> {
        let mut fields = vec![
            self.key.stored_as("record_id"),
            Field::data("text", FieldType::Text).stored_as("body"),
            Field::data("category", FieldType::Text).indexed(),
            Field::data("number", FieldType::Integer).indexed(),
            Field::data("ratio", FieldType::Float).indexed(),
            Field::data("flag", FieldType::Bool).indexed(),
            Field::data("tags", FieldType::list_of(FieldType::Json)).indexed(),
            Field::vector("embedding", self.dimensions)
                .stored_as("contentVector")
                .index(self.index)
                .metric(self.metric)
                .provider_option("azure_documentdb", self.options),
        ];
        if self.second_vector {
            let second = Field::vector("secondary", self.dimensions).stored_as("titleVector");
            fields.push(second.index(IndexKind::IvfFlat));
        }
        Ok(Definition::new(fields)?.named("documents"))
    }
}

pub fn definition() -> Definition {
    Fields::default().build().unwrap()
}

pub fn map(value: Value) -> JsonMap {
    serde_json::from_value(value).unwrap()
}

pub fn record(id: impl Into<Value>, changes: Value) -> JsonMap {
    let mut record = map(json!({
        "id": id.into(),
        "text": "Azure DocumentDB",
        "category": "database",
        "number": 1,
        "ratio": 1.5,
        "flag": true,
        "tags": ["azure", 1, true, null],
        "embedding": [1.0, 0.0, 0.0],
    }));
    record.extend(map(changes));
    record
}

pub fn keep() -> UpsertOptions {
    UpsertOptions::keep_vectors()
}

/// A server and a collection. The collection is not on the server yet.
pub async fn open(definition: Definition) -> (Fake, Result<Table>) {
    let fake = Fake::new().await;
    let store = DocumentDbStore::new(fake.database().await);
    (fake, Collection::open(&store, None, definition))
}

pub async fn opened(definition: Definition) -> (Fake, Table) {
    let (fake, table) = open(definition).await;
    (fake, table.unwrap())
}

pub async fn collection() -> (Fake, Table) {
    opened(definition()).await
}

/// The collection with its indexes, and a server without the commands so far.
pub async fn ready(definition: Definition) -> (Fake, Table) {
    let (fake, table) = opened(definition).await;
    table.ensure_exists().await.unwrap();
    fake.forget();
    (fake, table)
}

/// The last command with this name.
pub fn last(fake: &Fake, name: &str) -> Document {
    fake.commands(name).pop().unwrap()
}

/// The documents that the last command writes.
pub fn written(fake: &Fake) -> Vec<Document> {
    let command = last(fake, "update");
    let updates = command.get_array("updates").unwrap().iter();
    let updates = updates.map(|update| update.as_document().unwrap());
    updates
        .map(|update| update.get_document("u").unwrap().clone())
        .collect()
}

pub fn near() -> Search {
    Search::vector([1.0, 0.0, 0.0])
}

pub async fn find(table: &Table, search: Search) -> Result<Vec<SearchResult<JsonMap>>> {
    table.search(search).await?.collect().await
}

/// The stages of the last search.
pub fn pipeline(fake: &Fake) -> Vec<Document> {
    let command = last(fake, "aggregate");
    let stages = command.get_array("pipeline").unwrap().iter();
    stages
        .map(|stage| stage.as_document().unwrap().clone())
        .collect()
}

/// The part of the last search for the index.
pub fn cosmos_search(fake: &Fake) -> Document {
    let first = pipeline(fake).remove(0);
    let search = first.get_document("$search").unwrap();
    search.get_document("cosmosSearch").unwrap().clone()
}

/// An answer with these documents.
pub fn page(documents: Vec<Document>) -> Document {
    let found = Bson::from(documents);
    mongodb::bson::doc! {
        "ok": 1,
        "cursor": { "id": 0_i64, "ns": "vectors.documents", "firstBatch": found },
    }
}
