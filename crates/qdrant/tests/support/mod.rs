//! Collections and records for the tests.

pub mod server;

use agent_framework_qdrant::QdrantStore;
use agent_framework_types::{Error, JsonMap, Result};
use agent_framework_vectors::testing::{Answer, FakeService};
use agent_framework_vectors::{
    Collection, Definition, Field, FieldType, Metric, Search, SearchResult, UpsertOptions,
};
use serde_json::{Value, json};

/// The fields of most tests.
pub fn definition() -> Definition {
    let vector = |name: &str| Field::vector(name, 3).metric(Metric::DotProduct);
    Definition::new([
        Field::key("id", FieldType::Integer).stored_as("point_key"),
        Field::data("text", FieldType::Text).stored_as("body"),
        Field::data("number", FieldType::Float)
            .stored_as("price")
            .indexed(),
        Field::data("integer", FieldType::Integer),
        Field::data("flag", FieldType::Bool),
        Field::data("tags", FieldType::list_of(FieldType::Json)),
        vector("embedding").stored_as("dense_text"),
        vector("image").stored_as("dense_image"),
    ])
    .unwrap()
}

pub fn map(value: Value) -> JsonMap {
    serde_json::from_value(value).unwrap()
}

/// A record with this id, and with other values for some fields.
pub fn record(id: impl Into<Value>, changes: Value) -> JsonMap {
    let id = id.into();
    let mut record = map(json!({
        "id": id,
        "text": "hello",
        "number": id.as_f64().unwrap_or(0.0),
        "integer": id,
        "flag": true,
        "tags": ["one", "two"],
        "embedding": [1.0, 0.0, 0.0],
        "image": [0.0, 1.0, 0.0],
    }));
    record.extend(map(changes));
    record
}

pub fn records(ids: impl IntoIterator<Item = u64>) -> Vec<JsonMap> {
    ids.into_iter().map(|id| record(id, json!({}))).collect()
}

/// The compiler cannot find the type of a bare `[]`.
pub const NONE: [JsonMap; 0] = [];

pub type Table = Collection<JsonMap>;

pub fn open(service: &FakeService, name: &str, definition: Definition) -> Result<Table> {
    Collection::open(&QdrantStore::over(service.clone()), name, definition)
}

/// The collection `test` on a server that must not get a request.
pub fn unused() -> (FakeService, Table) {
    let service = FakeService::unused();
    let table = open(&service, "test", definition()).unwrap();
    (service, table)
}

/// The collection `test` on a server with these answers.
pub fn prepared(answers: Vec<Answer>) -> (FakeService, Table) {
    let service = FakeService::in_order(answers);
    let table = open(&service, "test", definition()).unwrap();
    (service, table)
}

/// A good answer.
#[expect(clippy::needless_pass_by_value, reason = "short calls")]
pub fn result(result: Value) -> Answer {
    Answer::Json(200, json!({ "result": result }))
}

pub async fn write(table: &Table, records: &[JsonMap]) -> Result<Vec<Value>> {
    let keys = table
        .upsert_with(records, &UpsertOptions::keep_vectors())
        .await?;
    Ok(keys
        .iter()
        .map(agent_framework_vectors::Key::to_json)
        .collect())
}

pub async fn find(table: &Table, search: Search) -> Result<Vec<SearchResult<JsonMap>>> {
    table.search(search).await?.collect().await
}

pub fn ids(records: &[JsonMap]) -> Vec<Value> {
    records.iter().map(|record| record["id"].clone()).collect()
}

pub fn found_ids(found: &[SearchResult<JsonMap>]) -> Vec<Value> {
    found
        .iter()
        .map(|found| found.record["id"].clone())
        .collect()
}

/// The status of the service that is in the chain of causes.
pub fn status(error: &Error) -> Option<u16> {
    error
        .downcast_ref::<agent_framework_transport::ServiceError>()?
        .status
        .map(|status| status.as_u16())
}
