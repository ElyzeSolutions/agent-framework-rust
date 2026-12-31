//! The definition, the records and the databases of the tests.

use std::sync::Arc;

use agent_framework_oracle::OracleStore;
use agent_framework_sql::testing::FakeDatabase;
use agent_framework_sql::{Row, SqlValue};
use agent_framework_types::{JsonMap, Result};
use agent_framework_vectors::{Collection, Definition, Field, FieldType, Key, UpsertOptions};
use serde_json::{Value, json};

/// The fields of the documents. A test changes the ones that it needs in another form.
pub struct Fields {
    pub key: Field,
    pub text: Field,
    pub embedding: Field,
    pub more: Vec<Field>,
}

impl Default for Fields {
    fn default() -> Self {
        Self {
            key: key(FieldType::Text),
            text: text(FieldType::Text),
            embedding: embedding(3),
            more: Vec::new(),
        }
    }
}

impl Fields {
    pub fn definition(self) -> Definition {
        let mut fields = vec![
            self.key,
            self.text,
            Field::data("number", FieldType::Integer),
            Field::data("flag", FieldType::Bool),
            self.embedding,
        ];
        fields.extend(self.more);
        Definition::new(fields).unwrap().named("AF_DOCUMENTS")
    }

    pub fn open(self, database: &FakeDatabase) -> Collection<Value> {
        open(database, self.definition())
    }
}

pub fn key(ty: FieldType) -> Field {
    Field::key("id", ty).stored_as("doc\"id")
}

pub fn text(ty: FieldType) -> Field {
    Field::data("text", ty).stored_as("body text")
}

pub fn embedding(dimensions: usize) -> Field {
    Field::vector("embedding", dimensions).stored_as("dense vector")
}

pub fn store(database: &FakeDatabase) -> OracleStore {
    let builder = OracleStore::builder().database(Arc::new(database.clone()));
    builder.build().unwrap()
}

pub fn open(database: &FakeDatabase, definition: Definition) -> Collection<Value> {
    Collection::open(&store(database), None, definition).unwrap()
}

pub fn documents(database: &FakeDatabase) -> Collection<Value> {
    Fields::default().open(database)
}

pub fn record(id: impl Into<Value>, changes: Value) -> Value {
    let mut record = json!({
        "id": id.into(),
        "text": "Hello Oracle",
        "number": 2,
        "flag": true,
        "embedding": [1.0, 0.0, 0.0],
    });
    record.as_object_mut().unwrap().extend(object(changes));
    record
}

/// The row of a record without its vector, as the server gives it.
pub fn row(id: &str, text: &str, number: i64, flag: bool) -> Row {
    let flag = SqlValue::Integer(flag.into());
    vec![id.into(), text.into(), number.into(), flag]
}

pub fn object(value: Value) -> JsonMap {
    let Value::Object(map) = value else {
        panic!("{value} is not an object");
    };
    map
}

pub async fn write(collection: &Collection<Value>, records: &[Value]) -> Result<Vec<Key>> {
    let options = UpsertOptions::keep_vectors();
    collection.upsert_with(records, &options).await
}
