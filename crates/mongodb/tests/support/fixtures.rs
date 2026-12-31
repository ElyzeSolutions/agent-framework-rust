//! Collections and records for the tests of the store for MongoDB.

use agent_framework_mongodb::MongoStore;
use agent_framework_types::{JsonMap, Result};
use agent_framework_vectors::{Collection, Definition, Field, FieldType, Metric, UpsertOptions};
use mongodb::bson::{Document, doc};
use serde_json::{Value, json};

use crate::support::Fake;

pub type Table = Collection<JsonMap>;

pub fn definition() -> Definition {
    let text = FieldType::Text;
    let fields = [
        Field::key("id", FieldType::Integer).stored_as("document_key"),
        Field::data("text", text.clone()).stored_as("body"),
        Field::data("number", FieldType::Float).indexed(),
        Field::data("integer", FieldType::Integer).indexed(),
        Field::data("flag", FieldType::Bool).indexed(),
        Field::data("tags", FieldType::list_of(text)),
        Field::vector("embedding", 3)
            .stored_as("dense_text")
            .provider_option("mongodb", json!({ "index_name": "text_vector_index" })),
        Field::vector("image", 3)
            .stored_as("dense_image")
            .metric(Metric::DotProduct),
    ];
    Definition::new(fields).unwrap()
}

/// The definition without its second vector.
pub fn one_vector() -> Definition {
    let definition = definition();
    Definition::new(definition.fields().iter().take(7).cloned()).unwrap()
}

pub fn object_id() -> FieldType {
    FieldType::Other("ObjectId".to_owned())
}

pub fn map(value: Value) -> JsonMap {
    serde_json::from_value(value).unwrap()
}

pub fn record(id: i64, changes: Value) -> JsonMap {
    let mut record = map(json!({
        "id": id,
        "text": "hello",
        "number": f64::from(i32::try_from(id).unwrap()),
        "integer": id,
        "flag": true,
        "tags": ["one", "two"],
        "embedding": [1.0, 0.0, 0.0],
        "image": [0.0, 1.0, 0.0],
    }));
    record.extend(map(changes));
    record
}

pub fn keep() -> UpsertOptions {
    UpsertOptions::keep_vectors()
}

/// A server and a collection. The collection is not on the server yet.
pub async fn open(name: &str, definition: Definition) -> (Fake, Result<Table>) {
    let fake = Fake::new().await;
    let store = MongoStore::new(fake.database().await);
    (fake, Collection::open(&store, name, definition))
}

pub async fn opened(name: &str, definition: Definition) -> (Fake, Table) {
    let (fake, table) = open(name, definition).await;
    (fake, table.unwrap())
}

/// The collection of most tests.
pub async fn collection() -> (Fake, Table) {
    opened("test", definition()).await
}

/// The collection with its indexes, and a server without the commands so far.
pub async fn ready() -> (Fake, Table) {
    let (fake, table) = collection().await;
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

/// The index of the vector field `embedding`.
pub fn text_index() -> Document {
    doc! {
        "fields": [
            { "type": "vector", "path": "dense_text", "numDimensions": 3_i64, "similarity": "cosine" },
            { "type": "filter", "path": "_id" },
            { "type": "filter", "path": "number" },
            { "type": "filter", "path": "integer" },
            { "type": "filter", "path": "flag" },
        ]
    }
}
