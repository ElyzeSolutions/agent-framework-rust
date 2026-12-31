//! `test_in_memory.py`.

mod collection;
mod filters;
mod scalars;
mod scores;
mod search;

use agent_framework_types::{JsonMap, Result};
use agent_framework_vectors::{
    Collection, Definition, Element, Field, FieldType, Filter, InMemoryStore, List, Metric, Search,
    UpsertOptions,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::support::object;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Document {
    id: String,
    text: String,
    category: String,
    rating: i64,
    tags: Vec<String>,
    optional: Option<String>,
    #[serde(default)]
    vector: Option<Vec<f64>>,
}

impl Document {
    fn new(id: &str, vector: impl Into<Option<[f64; 2]>>) -> Self {
        Self {
            id: id.to_owned(),
            text: "text".to_owned(),
            category: "travel".to_owned(),
            rating: 5,
            tags: Vec::new(),
            optional: None,
            vector: vector.into().map(Vec::from),
        }
    }

    fn without_vector(self) -> Self {
        Self {
            vector: None,
            ..self
        }
    }
}

fn one() -> Document {
    Document {
        text: "Luxury hotel".to_owned(),
        tags: vec!["wifi".to_owned(), "pool".to_owned()],
        optional: Some("featured".to_owned()),
        ..Document::new("one", [1.0, 0.0])
    }
}

fn two() -> Document {
    Document {
        text: "Budget hostel".to_owned(),
        category: "work".to_owned(),
        rating: 3,
        tags: vec!["wifi".to_owned()],
        ..Document::new("two", [0.0, 1.0])
    }
}

fn document_definition() -> Definition {
    let fields = [
        Field::key("id", FieldType::Text),
        Field::data("text", FieldType::Text),
        Field::data("category", FieldType::Text),
        Field::data("rating", FieldType::Integer),
        Field::data("tags", FieldType::list_of(FieldType::Text)),
        Field::data("optional", FieldType::Text),
        wide_vector().metric(Metric::CosineSimilarity),
    ];
    Definition::new(fields).unwrap().named("documents")
}

/// Python has only 64 bit floats, and the tests use numbers that a 32 bit float does not have.
fn wide_vector() -> Field {
    Field::vector("vector", 2).element(Element::Float64)
}

async fn documents(records: &[Document]) -> Collection<Document> {
    let collection = Collection::open(&InMemoryStore::new(), None, document_definition()).unwrap();
    collection.ensure_exists().await.unwrap();
    write(&collection, records).await.unwrap();
    collection
}

/// A collection of JSON records with these fields after `id`.
async fn collection_of(fields: impl IntoIterator<Item = Field>) -> Collection<JsonMap> {
    let key = Field::key("id", FieldType::Text);
    let definition = Definition::new([key].into_iter().chain(fields)).unwrap();
    let collection = Collection::open(&InMemoryStore::new(), "records", definition).unwrap();
    collection.ensure_exists().await.unwrap();
    collection
}

/// Writes records that have their vectors.
async fn write<T: agent_framework_vectors::Record>(
    collection: &Collection<T>,
    records: &[T],
) -> Result<()> {
    let options = UpsertOptions::keep_vectors();
    collection.upsert_with(records, &options).await.map(drop)
}

async fn write_json(collection: &Collection<JsonMap>, records: impl IntoIterator<Item = Value>) {
    let records: Vec<_> = records.into_iter().map(object).collect();
    write(collection, &records).await.unwrap();
}

fn query() -> Search {
    Search::vector([1.0_f64, 0.0])
}

fn id_of(record: &JsonMap) -> String {
    record["id"].as_str().unwrap().to_owned()
}

/// The ids and the scores of a search.
async fn scored(collection: &Collection<JsonMap>, search: Search) -> Result<Vec<(String, f64)>> {
    let found = collection.search(search).await?.collect().await?;
    let found = found.iter();
    Ok(found
        .map(|found| (id_of(&found.record), found.score.unwrap()))
        .collect())
}

async fn listed(collection: &Collection<JsonMap>, filter: Filter) -> Result<Vec<String>> {
    let found = collection.list(List::new().filter(filter)).await?;
    Ok(found.iter().map(id_of).collect())
}

async fn found(collection: &Collection<Document>, filter: Filter) -> Result<Vec<String>> {
    let results = collection.search(query().filter(filter).top(10)).await?;
    let results = results.collect().await?;
    Ok(results.into_iter().map(|found| found.record.id).collect())
}
