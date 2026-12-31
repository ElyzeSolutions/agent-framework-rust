//! The definition and the records of the tests.

use std::sync::Arc;

use agent_framework_sql::testing::FakeDatabase;
use agent_framework_sql::{Row, SqlValue, Statement};
use agent_framework_sql_server::SqlServerStore;
use agent_framework_types::{Error, JsonMap, Result};
use agent_framework_vectors::{
    Collection, Definition, Field, FieldType, Filter, Key, List, UpsertOptions,
};
use serde_json::{Value, json};

pub fn definition() -> Definition {
    let fields = [
        Field::key("id", FieldType::Text).stored_as("record]id"),
        Field::data("text", FieldType::Text)
            .stored_as("body [text]")
            .indexed(),
        Field::data("count", FieldType::Integer),
        Field::data("ratio", FieldType::Float),
        Field::data("flag", FieldType::Bool),
        Field::data("tags", FieldType::list_of(FieldType::Json)),
        Field::vector("embedding", 3).stored_as("vector [one]"),
    ];
    Definition::new(fields).unwrap().named("documents")
}

pub fn record(id: &str, changes: Value) -> Value {
    let mut record = json!({
        "id": id,
        "text": "literal %_[abc]!",
        "count": 1,
        "ratio": 0.5,
        "flag": true,
        "tags": ["tag"],
        "embedding": [1.0, 0.0, 0.0],
    });
    record.as_object_mut().unwrap().extend(object(changes));
    record
}

/// The row of a record without its vector, as the server gives it.
pub fn row(id: &str, text: &str, count: i64, tags: &str) -> Row {
    let (ratio, flag) = (SqlValue::Float(0.5), SqlValue::Bool(true));
    vec![
        id.into(),
        text.into(),
        count.into(),
        ratio,
        flag,
        tags.into(),
    ]
}

pub fn object(value: Value) -> JsonMap {
    let Value::Object(map) = value else {
        panic!("{value} is not an object");
    };
    map
}

pub fn store(database: &FakeDatabase) -> SqlServerStore {
    let builder = SqlServerStore::builder().database(Arc::new(database.clone()));
    builder.build().unwrap()
}

pub fn open(database: &FakeDatabase, definition: Definition) -> Collection<Value> {
    Collection::open(&store(database), "documents", definition).unwrap()
}

pub fn documents(database: &FakeDatabase) -> Collection<Value> {
    open(database, definition())
}

/// A collection with a text as its key and these fields.
pub fn small(database: &FakeDatabase, fields: Vec<Field>) -> Collection<Value> {
    let mut all = vec![Field::key("id", FieldType::Text)];
    all.extend(fields);
    open(database, Definition::new(all).unwrap())
}

pub async fn write(collection: &Collection<Value>, records: &[Value]) -> Result<Vec<Key>> {
    let options = UpsertOptions::keep_vectors();
    collection.upsert_with(records, &options).await
}

/// The condition of a statement, and its values without the ones of the page.
pub async fn try_condition(filter: Filter) -> Result<(String, Vec<SqlValue>), Error> {
    let database = FakeDatabase::default();
    documents(&database)
        .list(List::new().filter(filter))
        .await?;
    let Statement { text, mut values } = database.last();
    values.truncate(values.len() - 2);
    let (_, text) = text.split_once(" WHERE ").unwrap();
    let (text, _) = text.split_once(" ORDER BY ").unwrap();
    Ok((text.to_owned(), values))
}
