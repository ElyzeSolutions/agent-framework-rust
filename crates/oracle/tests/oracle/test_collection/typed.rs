//! Records with a type of the program.

use agent_framework_sql::testing::FakeDatabase;
use agent_framework_sql::{Row, SqlValue};
use agent_framework_types::ErrorKind;
use agent_framework_vectors::{
    Collection, Definition, Field, FieldType, Filter, GetOptions, List, Search, Vector,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::conftest::store;

const ID: Uuid = Uuid::from_u128(1);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct TypedDocument {
    id: Uuid,
    text: String,
    embedding: Option<Vec<f32>>,
}

fn document(embedding: Option<Vec<f32>>) -> TypedDocument {
    TypedDocument {
        id: ID,
        text: "one".to_owned(),
        embedding,
    }
}

fn open(row: Row) -> Collection<TypedDocument> {
    let fields = [
        Field::key("id", FieldType::Uuid),
        Field::data("text", FieldType::Text),
        Field::vector("embedding", 3),
    ];
    let definition = Definition::new(fields).unwrap();
    let database = FakeDatabase::with_rows(vec![row]);
    Collection::open(&store(&database), "AF_TYPED", definition).unwrap()
}

fn row(rest: impl IntoIterator<Item = SqlValue>) -> Row {
    let id = ID.to_string().as_str().into();
    [id, "one".into()].into_iter().chain(rest).collect()
}

fn native() -> SqlValue {
    SqlValue::Vector(Vector::F32(vec![1.0, 0.0, 0.0]))
}

fn unit() -> Vec<f32> {
    vec![1.0, 0.0, 0.0]
}

#[tokio::test]
async fn test_typed_model_deserializes_native_vectors() {
    let options = GetOptions::new().include_vectors();
    let read = open(row([native()])).get_with([ID], &options).await;
    let [read] = read.unwrap().try_into().unwrap();
    assert_eq!(read.id, ID);
    assert_eq!(read.embedding, Some(unit()));
}

#[tokio::test]
async fn test_typed_model_get_deserializes_native_vectors() {
    for (value, expected) in [(native(), Some(unit())), (SqlValue::Null, None)] {
        let documents = open(row([value]));
        let expected = [document(expected)];
        let options = GetOptions::new().include_vectors();
        let read = documents.get_with([ID], &options).await.unwrap();
        assert_eq!(read, expected);
        let list = List::new().filter(Filter::eq("text", "one"));
        let read = documents.list(list.include_vectors()).await.unwrap();
        assert_eq!(read, expected);
    }
}

#[tokio::test]
async fn test_typed_model_search_deserializes_native_vectors() {
    let search = || Search::vector(vec![1.0_f32, 0.0, 0.0]);
    let distance = || SqlValue::Float(0.0);
    for (row, search, expected) in [
        (
            row([native(), distance()]),
            search().include_vectors(),
            Some(unit()),
        ),
        (row([distance()]), search(), None),
    ] {
        let results = open(row).search(search).await.unwrap();
        let results = results.collect().await.unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].record, document(expected));
        assert_eq!(results[0].score, Some(0.0));
    }
}

/// Python also refuses a list of numbers, because its driver gives an array. A Rust value has a type, so a list cannot come here.
#[tokio::test]
async fn test_typed_model_get_rejects_invalid_native_vectors() {
    let short = SqlValue::Vector(Vector::F32(vec![1.0]));
    for wrong in [SqlValue::Float(1.0), "1,0,0".into(), short] {
        let options = GetOptions::new().include_vectors();
        let read = open(row([wrong])).get_with([ID], &options).await;
        let error = read.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
        assert!(error.to_string().contains("'embedding'"), "{error}");
    }
}
