//! Tables, records and keys.

use agent_framework_sql::testing::{Event, FakeDatabase};
use agent_framework_sql::{SqlValue, Statement, driver_error};
use agent_framework_types::{ErrorKind, JsonMap};
use agent_framework_vectors::store::VectorStore;
use agent_framework_vectors::{
    Collection, Definition, Field, FieldType, GetOptions, Key, Search, UpsertOptions, Vector,
};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::conftest::{Shape, documents, record, store};

#[tokio::test]
async fn test_identifiers_are_quoted_not_executed() {
    let database = FakeDatabase::default();
    for (name, quoted) in [
        (
            "a\"; DROP TABLE users; --",
            "\"a\"\"; DROP TABLE users; --\"",
        ),
        ("public.documents", "\"public.documents\""),
    ] {
        let store = store(&database);
        store
            .delete_collection(name, &JsonMap::new())
            .await
            .unwrap();
        let expected = format!("DROP TABLE IF EXISTS \"public\".{quoted}");
        assert_eq!(database.last().text, expected);
    }
}

#[tokio::test]
async fn test_keys_are_strict() {
    for (key, value) in [
        (FieldType::Integer, json!(true)),
        (FieldType::Integer, json!("1")),
        (FieldType::Uuid, json!(1)),
        (FieldType::Text, json!(1)),
    ] {
        let database = FakeDatabase::default();
        let shape = Shape {
            key: key.clone(),
            ..Shape::default()
        };
        let documents = documents(&database, shape);
        let records = [record(value.clone(), json!({}))];
        let result = documents
            .upsert_with(&records, &UpsertOptions::keep_vectors())
            .await;
        assert!(result.is_err(), "{key} {value}");
        let read = match value {
            Value::String(text) => documents.get([Key::Text(text)]).await,
            Value::Number(number) => documents.get([number.as_i64().unwrap()]).await,
            // A key in Rust is never a flag.
            _ => continue,
        };
        assert!(read.is_err(), "{key}");
        assert_eq!(database.events(), Vec::new());
    }
}

#[tokio::test]
async fn test_lifecycle_sql_is_scoped() {
    let database = FakeDatabase::default();
    let documents = documents(&database, Shape::default());
    documents.ensure_exists().await.unwrap();
    let statements = database.statements();
    assert!(statements[0].text.contains("pg_advisory_xact_lock"));
    let create = &statements[1].text;
    assert!(create.starts_with("CREATE TABLE IF NOT EXISTS \"public\".\"documents\""));
    assert!(create.contains("\"body \"\"text\"\"\" text"));
    for Statement { text, .. } in &statements {
        assert!(
            !text.contains("EXTENSION") && !text.contains("SCHEMA"),
            "{text}"
        );
    }
    documents.ensure_deleted().await.unwrap();
    let expected = "DROP TABLE IF EXISTS \"public\".\"documents\"";
    assert_eq!(database.last().text, expected);
}

/// The framework sends only the last record of a key to the store.
#[tokio::test]
async fn test_sql_upsert_returning_and_duplicate_key_order() {
    let database = FakeDatabase::with_rows(vec![vec!["same".into()]]);
    let documents = documents(&database, Shape::default());
    let records = [
        record("same", json!({"number": 1})),
        record("same", json!({"number": 2})),
    ];
    let keys = documents
        .upsert_with(&records, &UpsertOptions::keep_vectors())
        .await;
    assert_eq!(keys.unwrap(), [Key::from("same"), Key::from("same")]);
    let statements = database.statements();
    assert_eq!(statements.len(), 1);
    let Statement { text, values } = &statements[0];
    assert!(text.contains("ON CONFLICT") && text.contains("RETURNING"));
    assert_eq!(values[0], "same");
    assert_eq!(values[2], SqlValue::Integer(2));
}

#[tokio::test]
async fn test_generated_insert_does_not_overwrite_on_identity_collision() {
    let database = FakeDatabase::with_rows(vec![vec![SqlValue::Integer(1)]]);
    let shape = Shape {
        key: FieldType::Integer,
        generated: true,
        ..Shape::default()
    };
    let documents = documents(&database, shape);
    let records = [record(Value::Null, json!({}))];
    let keys = documents
        .upsert_with(&records, &UpsertOptions::keep_vectors())
        .await;
    assert_eq!(keys.unwrap(), [Key::Integer(1)]);
    let text = database.last().text;
    assert!(text.starts_with("INSERT INTO") && !text.contains("ON CONFLICT"));
}

#[tokio::test]
async fn test_upsert_missing_returning_key_fails() {
    let database = FakeDatabase::default();
    let documents = documents(&database, Shape::default());
    let records = [record("one", json!({}))];
    let result = documents
        .upsert_with(&records, &UpsertOptions::keep_vectors())
        .await;
    let error = result.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
}

#[tokio::test]
async fn test_vectors_excluded_from_projection() {
    let database = FakeDatabase::default();
    let documents = documents(&database, Shape::default());
    documents.get(["one"]).await.unwrap();
    assert!(!database.last().text.contains("\"dense vector\""));
    let options = GetOptions::new().include_vectors();
    documents.get_with(["one"], &options).await.unwrap();
    assert!(database.last().text.contains("\"dense vector\""));
}

/// The framework answers an empty list itself, so this asks the store directly.
#[tokio::test]
async fn test_closed_collection_rejects_empty_batches() {
    let database = FakeDatabase::default();
    let store = store(&database);
    let definition = Shape::default().definition();
    let documents = Collection::<Value>::open(&store, None, definition).unwrap();
    store.close().await;
    let (raw, options) = (documents.raw(), JsonMap::new());
    for error in [
        raw.upsert(Vec::new(), &options).await.map(drop),
        raw.get(&[], false, &options).await.map(drop),
        raw.delete(&[], &options).await,
    ] {
        assert!(error.unwrap_err().to_string().contains("closed"));
    }
    assert_eq!(database.events(), Vec::new());
}

#[tokio::test]
async fn test_core_dimension_rejection_precedes_io() {
    let database = FakeDatabase::default();
    let documents = documents(&database, Shape::default());
    let records = [
        record("one", json!({})),
        record("two", json!({"embedding": [1.0]})),
    ];
    let result = documents
        .upsert_with(&records, &UpsertOptions::keep_vectors())
        .await;
    assert!(result.unwrap_err().to_string().contains("index 1"));
    let error = documents
        .search(Search::vector(vec![1.0_f32]))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("dimensions"), "{error}");
    assert_eq!(database.events(), Vec::new());
}

#[tokio::test]
async fn test_empty_batches_do_not_acquire_connection() {
    let database = FakeDatabase::default();
    let documents = documents(&database, Shape::default());
    let keys = documents
        .upsert_with(&[], &UpsertOptions::keep_vectors())
        .await;
    assert_eq!(keys.unwrap(), []);
    assert_eq!(
        documents.get(Vec::<Key>::new()).await.unwrap(),
        Vec::<Value>::new()
    );
    documents.delete(Vec::<Key>::new()).await.unwrap();
    let (raw, options) = (documents.raw(), JsonMap::new());
    assert_eq!(raw.upsert(Vec::new(), &options).await.unwrap(), []);
    raw.delete(&[], &options).await.unwrap();
    assert_eq!(database.events(), Vec::new());
}

#[tokio::test]
async fn test_borrowed_client_not_closed_and_driver_errors_chained() {
    let database = FakeDatabase::new(|_| Err(driver_error("PostgreSQL", "broken")));
    let store = store(&database);
    let options = JsonMap::new();
    let error = store.list_collections(&options).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
    let source = std::error::Error::source(&error).unwrap();
    assert_eq!(source.to_string(), "broken");
    store.close().await;
    store.close().await;
    assert!(!database.events().contains(&Event::Close));
    let error = store.list_collections(&options).await.unwrap_err();
    assert!(error.to_string().contains("closed"));
}

#[tokio::test]
async fn test_store_collection_close_does_not_close_owned_pool() {
    let database = FakeDatabase::default();
    let store = store(&database);
    let open = || Collection::<Value>::open(&store, None, Shape::default().definition()).unwrap();
    drop(open());
    open().get(["one"]).await.unwrap();
    let late = open();
    store.close().await;
    store.close().await;
    assert!(late.get(["one"]).await.is_err());
}

#[tokio::test]
async fn test_normal_float_vectors_restore_typed_models() {
    #[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
    struct Typed {
        id: Uuid,
        value: String,
        embedding: Option<Vec<f32>>,
    }
    let fields = [
        Field::key("id", FieldType::Uuid).auto_generated(),
        Field::data("value", FieldType::Text),
        Field::vector("embedding", 3),
    ];
    let id = Uuid::from_u128(1);
    let row = vec![
        SqlValue::Uuid(id),
        "text".into(),
        SqlValue::Vector(Vector::F32(vec![0.1, 1.0, 0.0])),
    ];
    let database = FakeDatabase::with_rows(vec![row]);
    let definition = Definition::new(fields).unwrap();
    let typed = Collection::<Typed>::open(&store(&database), "typed", definition).unwrap();
    let options = GetOptions::new().include_vectors();
    let records = typed.get_with([id], &options).await.unwrap();
    let (value, embedding) = ("text".to_owned(), Some(vec![0.1, 1.0, 0.0]));
    assert_eq!(
        records,
        [Typed {
            id,
            value,
            embedding
        }]
    );
}
