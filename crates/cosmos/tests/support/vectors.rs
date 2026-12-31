//! Collections and records for the tests of the store of vectors.

use agent_framework_core::types::{JsonMap, Result};
use agent_framework_cosmos::CosmosStore;
use agent_framework_vectors::{
    Collection, Definition, Element, Field, FieldType, IndexKind, Metric, Search, SearchResult,
    UpsertOptions,
};
use serde_json::{Value, json};

use super::{Fake, Seen};

pub type Table = Collection<JsonMap>;

pub const OPTIONS: &str = "azure_cosmos";

/// The fields before the vectors.
pub fn data_fields() -> Vec<Field> {
    vec![
        Field::key("key", FieldType::Text).stored_as("id"),
        Field::data("text", FieldType::Text)
            .stored_as("content")
            .indexed(),
        Field::data("count", FieldType::Integer).indexed(),
        Field::data("active", FieldType::Bool).indexed(),
        Field::data("tags", FieldType::list_of(FieldType::Text)).indexed(),
        Field::data("optional", FieldType::Text).indexed(),
    ]
}

/// The fields of most tests, with a change of the vector field.
pub fn definition_with(
    dimensions: usize,
    change: impl FnOnce(Field) -> Field,
) -> Result<Definition> {
    let vector = Field::vector("vector", dimensions).stored_as("embedding");
    let vector = vector.metric(Metric::CosineSimilarity);
    let mut fields = data_fields();
    fields.push(change(vector));
    Ok(Definition::new(fields)?.named("items"))
}

pub fn definition() -> Definition {
    definition_with(3, |field| field).unwrap()
}

/// The vector field has these options.
pub fn with_options(dimensions: usize, index: IndexKind, options: Value) -> Result<Definition> {
    definition_with(dimensions, |field| {
        field.index(index).provider_option(OPTIONS, options)
    })
}

/// Two vector fields.
pub fn two_vectors(change: impl FnOnce(Field) -> Field) -> Definition {
    let first = definition_with(3, change).unwrap();
    let second = Field::vector("other_vector", 3)
        .stored_as("otherEmbedding")
        .element(Element::Uint8)
        .index(IndexKind::DiskAnn)
        .metric(Metric::EuclideanDistance);
    let fields = first.fields().iter().cloned().chain([second]);
    Definition::new(fields).unwrap().named("items")
}

pub fn map(value: Value) -> JsonMap {
    serde_json::from_value(value).unwrap()
}

pub fn record(key: &str, changes: Value) -> JsonMap {
    let mut record = map(json!({
        "key": key,
        "text": "hello",
        "count": 2,
        "active": true,
        "tags": ["a", "b"],
        "optional": null,
        "vector": [1.0, 0.0, 0.0],
    }));
    record.extend(map(changes));
    record
}

/// The same record as a caller reads it.
pub fn without_vector(mut record: JsonMap) -> JsonMap {
    record.remove("vector");
    record
}

pub fn store(fake: &Fake) -> CosmosStore {
    CosmosStore::new(fake.client(), "db1").unwrap()
}

pub fn open(store: &CosmosStore, definition: Definition) -> Result<Table> {
    Collection::open(store, None, definition)
}

/// A collection that is there, and its service without the requests so far.
pub async fn collection_of(definition: Definition) -> (Fake, Table) {
    let fake = Fake::new();
    let table = open(&store(&fake), definition).unwrap();
    table.ensure_exists().await.unwrap();
    fake.forget();
    (fake, table)
}

pub async fn collection() -> (Fake, Table) {
    collection_of(definition()).await
}

pub fn keep() -> UpsertOptions {
    UpsertOptions::keep_vectors()
}

pub async fn write(table: &Table, records: &[JsonMap]) {
    table.upsert_with(records, &keep()).await.unwrap();
}

pub fn vector() -> Search {
    Search::vector([1.0_f32, 0.0, 0.0])
}

pub async fn find(table: &Table, search: Search) -> Result<Vec<SearchResult<JsonMap>>> {
    table.search(search).await?.collect().await
}

/// The last query.
pub fn last(fake: &Fake) -> Seen {
    fake.queries().pop().unwrap()
}

/// The values of the parameters of a query.
pub fn values(seen: &Seen) -> Vec<Value> {
    let parameters = seen.body["parameters"].as_array().unwrap().iter();
    parameters
        .map(|parameter| parameter["value"].clone())
        .collect()
}

pub fn keys(records: &[JsonMap]) -> Vec<&str> {
    let keys = records.iter().map(|record| record["key"].as_str().unwrap());
    keys.collect()
}
