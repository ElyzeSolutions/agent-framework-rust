//! Records that come from the server.

use agent_framework_sql::testing::FakeDatabase;
use agent_framework_sql::{SqlValue, Statement};
use agent_framework_types::ErrorKind;
use agent_framework_vectors::{FieldType, Filter, GetOptions, Key, List, Vector};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::conftest::{Fields, documents, key, record, row, text};

#[tokio::test]
async fn test_retrieval_projects_vectors_only_when_requested() {
    let database = FakeDatabase::new(|statement| {
        let mut row = row("one", "Hello Oracle", 2, true);
        if statement.text.contains("dense vector") {
            row.push(SqlValue::Vector(Vector::F32(vec![1.0, 0.0, 0.0])));
        }
        Ok(vec![row])
    });
    let documents = documents(&database);
    let list = List::new().filter(Filter::gte("number", 2)).top(1).skip(3);
    let read = documents.list(list).await.unwrap();
    let mut plain = record("one", json!({}));
    plain.as_object_mut().unwrap().remove("embedding");
    assert_eq!(read, [plain]);
    let Statement { text, values } = database.last();
    assert!(!text.contains("dense vector") && text.contains("ORDER BY"));
    assert!(
        text.ends_with("OFFSET :3 ROWS FETCH NEXT :2 ROWS ONLY"),
        "{text}"
    );
    assert_eq!(values, [2, 1, 3].map(SqlValue::Integer));

    let options = GetOptions::new().include_vectors();
    let read = documents.get_with(["one"], &options).await.unwrap();
    assert_eq!(read, [record("one", json!({}))]);
    assert!(database.last().text.contains("t.\"dense vector\""));
}

/// JSON has integers and floats, and `2.0` is equal to 2.
#[tokio::test]
async fn test_get_applies_decimal_equality_after_core_filter_validation() {
    let database = FakeDatabase::with_rows(vec![row("one", "text", 2, true)]);
    let list = List::new().filter(Filter::eq("number", 2.0));
    let read = documents(&database).list(list).await.unwrap();
    assert_eq!(read[0]["number"], 2);
    let Statement { text, values } = database.last();
    assert!(text.contains("t.\"number\" = :1"), "{text}");
    assert_eq!(values[0], SqlValue::Integer(2));
}

/// The framework asks the store for each key once.
#[tokio::test]
async fn test_key_lookup_preserves_order_duplicates_and_chunks() {
    let database = FakeDatabase::new(|statement| {
        let rows = statement.values.iter().rev().map(|key| match key {
            SqlValue::Text(id) => row(id, "text", 1, false),
            other => panic!("{other:?}"),
        });
        Ok(rows.collect())
    });
    let mut keys = vec!["one".to_owned(), "two".to_owned()];
    keys.extend(vec!["one".to_owned(); 3]);
    keys.extend((0..499).map(|index| format!("key{index}")));
    let read = documents(&database)
        .get(keys.iter().cloned().map(Key::Text))
        .await
        .unwrap();
    let ids: Vec<_> = read.iter().map(|record| &record["id"]).collect();
    assert_eq!(ids, keys.iter().collect::<Vec<_>>());
    let statements = database.statements();
    assert_eq!(statements.len(), 2);
    assert_eq!(statements[0].values.len(), 500);
    assert!(statements[0].text.contains("IN (:1, :2, "));
    assert!(statements[1].text.contains("IN (:1)"));
}

#[tokio::test]
async fn test_get_rejects_native_vector_in_scalar_float_column() {
    let mut wrong = row("one", "", 2, true);
    wrong[1] = SqlValue::Vector(Vector::F32(vec![1.0, 0.0, 0.0]));
    let database = FakeDatabase::with_rows(vec![wrong]);
    let fields = Fields {
        text: text(FieldType::Float),
        ..Fields::default()
    };
    let error = fields.open(&database).get(["one"]).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
    assert!(error.to_string().contains("'text'"), "{error}");
}

#[tokio::test]
async fn test_uuid_key_lookup_uses_normalized_bind() {
    let id = Uuid::from_u128(1);
    let text = id.to_string();
    let database = FakeDatabase::with_rows(vec![row(&text, "text", 1, true)]);
    let fields = Fields {
        key: key(FieldType::Uuid),
        ..Fields::default()
    };
    let read: Vec<Value> = fields.open(&database).get([id]).await.unwrap();
    assert_eq!(read[0]["id"], json!(id));
    assert_eq!(database.last().values, [text.as_str()]);
}
