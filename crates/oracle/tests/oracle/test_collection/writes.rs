//! Records that go to the server.

use agent_framework_core::BoxFuture;
use agent_framework_core::embedding::{Embedding, EmbeddingClient, EmbeddingOptions, Embeddings};
use agent_framework_sql::SqlValue;
use agent_framework_sql::testing::{Event, FakeDatabase};
use agent_framework_types::ErrorKind::{InvalidType, InvalidValue};
use agent_framework_types::{Content, Result};
use agent_framework_vectors::{Element, Field, FieldType, Key, List, Search, Vector};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::conftest::{Fields, documents, embedding, key, record, text, write};

fn with_element(element: Element) -> Fields {
    Fields {
        embedding: embedding(3).element(element),
        ..Fields::default()
    }
}

#[tokio::test]
async fn test_native_vector_adapter() {
    let floats = json!([0.1, 1, 0]);
    for (element, given, expected) in [
        (Element::Float32, &floats, Vector::F32(vec![0.1, 1.0, 0.0])),
        (Element::Float64, &floats, Vector::F64(vec![0.1, 1.0, 0.0])),
        (
            Element::Int8,
            &json!([-128, 0, 127]),
            Vector::I8(vec![-128, 0, 127]),
        ),
    ] {
        let database = FakeDatabase::default();
        let items = with_element(element).open(&database);
        let records = [record("one", json!({"embedding": given}))];
        write(&items, &records).await.unwrap();
        assert_eq!(database.last().values[4], SqlValue::Vector(expected));
    }
}

#[tokio::test]
async fn test_bad_vectors_rejected() {
    let database = FakeDatabase::default();
    let documents = documents(&database);
    for (vector, kind) in [
        (json!("0,1,2"), InvalidType),
        (json!([true, 0, 1]), InvalidType),
        (json!([1, 2]), InvalidValue),
        (json!([1e100, 0, 1]), InvalidValue),
    ] {
        let name = vector.to_string();
        let records = [record("one", json!({"embedding": vector}))];
        let error = write(&documents, &records).await.unwrap_err();
        assert_eq!(error.kind(), kind, "{name}: {error}");
    }
    // JSON has no such numbers, but a search takes numbers of the program.
    for number in [f32::NAN, f32::INFINITY] {
        let search = Search::vector(vec![number, 0.0, 1.0]);
        let error = documents.search(search).await.err().unwrap();
        assert_eq!(error.kind(), InvalidValue, "{error}");
    }
    assert_eq!(database.events(), Vec::new());
}

/// Python also refuses `1.0`. The framework here takes a float without a part after the point as a whole number, for each store.
#[tokio::test]
async fn test_int8_vector_is_strict() {
    let database = FakeDatabase::default();
    let items = with_element(Element::Int8).open(&database);
    for vector in [json!([128, 0, 1]), json!([-129, 0, 1]), json!([1.5, 0, 1])] {
        let records = [record("one", json!({"embedding": vector}))];
        let error = write(&items, &records).await.unwrap_err();
        assert!(error.to_string().contains("int8"), "{error}");
    }
    let flag = [record("one", json!({"embedding": [true, 0, 1]}))];
    assert_eq!(write(&items, &flag).await.unwrap_err().kind(), InvalidType);
    assert_eq!(database.events(), Vec::new());
}

#[tokio::test]
async fn test_upsert_merges_batch_with_typed_binds() {
    let database = FakeDatabase::default();
    let second = json!({"text": "second", "embedding": [0, 1, 0], "flag": false});
    let records = [record("one", json!({})), record("two", second)];
    let keys = write(&documents(&database), &records).await.unwrap();
    assert_eq!(keys, ["one", "two"].map(Key::from));
    let events = database.events();
    assert_eq!(events.first(), Some(&Event::Begin));
    assert_eq!(events.last(), Some(&Event::Commit));
    let statements = database.statements();
    let [first, second] = &statements[..] else {
        panic!("{statements:?}");
    };
    assert_eq!(first.text, second.text);
    let start = "MERGE INTO \"AF_DOCUMENTS\" target USING (SELECT :1 AS \"doc\"\"id\", :2 AS \"body text\", ";
    assert!(first.text.starts_with(start), "{}", first.text);
    for part in [
        "FROM DUAL) source ON (target.\"doc\"\"id\" = source.\"doc\"\"id\")",
        "UPDATE SET target.\"body text\" = source.\"body text\", ",
        "WHEN NOT MATCHED THEN INSERT (",
    ] {
        assert!(first.text.contains(part), "{}", first.text);
    }
    let expected: [SqlValue; 5] = [
        "one".into(),
        "Hello Oracle".into(),
        2.into(),
        1.into(),
        SqlValue::Vector(Vector::F32(vec![1.0, 0.0, 0.0])),
    ];
    assert_eq!(first.values, expected);
    assert_eq!(second.values[1], "second");
    assert_eq!(second.values[3], SqlValue::Integer(0));
}

/// The driver module has the test of the types that the server gets.
#[tokio::test]
async fn test_nullable_vectors_and_float_data_have_explicit_bind_types() {
    let database = FakeDatabase::default();
    let fields = Fields {
        text: text(FieldType::Float),
        ..Fields::default()
    };
    let records = [
        record("first", json!({"text": 1.5, "embedding": null})),
        record("second", json!({"text": 2})),
    ];
    write(&fields.open(&database), &records).await.unwrap();
    let statements = database.statements();
    assert_eq!(statements[0].values[1], SqlValue::Float(1.5));
    assert_eq!(statements[0].values[4], SqlValue::Null);
    assert_eq!(statements[1].values[1], SqlValue::Float(2.0));
    let vector = &statements[1].values[4];
    assert!(matches!(vector, SqlValue::Vector(Vector::F32(_))));
}

struct Embedder;

impl EmbeddingClient for Embedder {
    fn embed<'a>(
        &'a self,
        inputs: &'a [Content],
        _: &'a EmbeddingOptions,
    ) -> BoxFuture<'a, Result<Embeddings>> {
        let texts: Vec<_> = inputs.iter().map(|input| input.as_text()).collect();
        assert_eq!(texts, [Some("source text")]);
        let answer = [Embedding::new([0.0_f32, 1.0, 0.0])];
        Box::pin(std::future::ready(Ok(answer.into_iter().collect())))
    }
}

#[tokio::test]
async fn test_embedding_generation_uses_the_shared_base_contract() {
    let database = FakeDatabase::default();
    let documents = documents(&database).with_embedder(Embedder);
    let source = record("one", json!({"embedding": "source text"}));
    documents.upsert(&[source]).await.unwrap();
    let expected = SqlValue::Vector(Vector::F32(vec![0.0, 1.0, 0.0]));
    assert_eq!(database.last().values[4], expected);
}

/// The framework sends only the last record of a key to the store.
#[tokio::test]
async fn test_upsert_multiple_vectors_and_repeated_keys() {
    let database = FakeDatabase::default();
    let fields = Fields {
        more: vec![Field::vector("second", 3).element(Element::Float64)],
        ..Fields::default()
    };
    let records = [
        record("same", json!({"second": [0, 1, 0]})),
        record("same", json!({"second": [1, 0, 0]})),
    ];
    let keys = write(&fields.open(&database), &records).await.unwrap();
    assert_eq!(keys, ["same", "same"].map(Key::from));
    let statements = database.statements();
    assert_eq!(statements.len(), 1);
    let expected = SqlValue::Vector(Vector::F64(vec![1.0, 0.0, 0.0]));
    assert_eq!(statements[0].values[5], expected);
}

#[tokio::test]
async fn test_invalid_keys_rejected_without_io() {
    let database = FakeDatabase::default();
    let documents = documents(&database);
    for wrong in [Value::Null, json!(""), json!(true), json!(3)] {
        let records = [record(wrong, json!({}))];
        let kind = write(&documents, &records).await.unwrap_err().kind();
        assert!(matches!(kind, InvalidType | InvalidValue), "{kind:?}");
    }
    // A key of a read is a text, a number or a UUID here.
    for wrong in [Key::from(""), Key::Integer(3)] {
        let kind = documents.get([wrong]).await.unwrap_err().kind();
        assert!(matches!(kind, InvalidType | InvalidValue), "{kind:?}");
    }
    assert_eq!(database.events(), Vec::new());
}

#[tokio::test]
async fn test_core_checks_batch_dimensions_before_writing() {
    let database = FakeDatabase::default();
    let documents = documents(&database);
    let records = [
        record("good", json!({})),
        record("bad", json!({"embedding": [1, 0]})),
    ];
    let error = write(&documents, &records).await.unwrap_err();
    assert!(error.to_string().contains("index 1"), "{error}");
    let search = documents.search(Search::vector(vec![1.0_f32])).await;
    let error = search.err().unwrap();
    assert!(error.to_string().contains("dimensions"), "{error}");
    assert_eq!(database.events(), Vec::new());
}

/// A read by key has no parameter to leave records out, so the compiler refuses the last call of the Python test.
#[tokio::test]
async fn test_empty_batches_and_unsupported_options_do_not_hit_database() {
    let database = FakeDatabase::default();
    let documents = documents(&database);
    assert_eq!(write(&documents, &[]).await.unwrap(), []);
    let nothing = Vec::<Key>::new;
    let read = documents.get(nothing()).await.unwrap();
    assert_eq!(read, Vec::<Value>::new());
    documents.delete(nothing()).await.unwrap();
    let list = List::new().provider_option("sql", "DROP TABLE AF_DOCUMENTS");
    let error = documents.list(list).await.unwrap_err();
    assert!(error.to_string().contains("sql"), "{error}");
    assert_eq!(database.events(), Vec::new());
}

/// Python sends the same key twice. The framework here sends each one once.
#[tokio::test]
async fn test_delete_is_bound_and_chunked() {
    let database = FakeDatabase::default();
    let keys = (0..502).map(|index| Key::Text(format!("first{index}")));
    documents(&database).delete(keys).await.unwrap();
    let statements = database.statements();
    let sizes: Vec<_> = statements.iter().map(|one| one.values.len()).collect();
    assert_eq!(sizes, [500, 2]);
    let first = &statements[0];
    let start = "DELETE FROM \"AF_DOCUMENTS\" WHERE \"doc\"\"id\" IN (:1, ";
    assert!(first.text.starts_with(start), "{}", first.text);
    assert!(!first.text.contains("first"));
    assert_eq!(first.values[0], "first0");
    let events = database.events();
    assert_eq!(events.first(), Some(&Event::Begin));
    assert_eq!(events.last(), Some(&Event::Commit));
}

#[tokio::test]
async fn test_uuid_upsert_returns_typed_key() {
    let database = FakeDatabase::default();
    let fields = Fields {
        key: key(FieldType::Uuid),
        ..Fields::default()
    };
    let id = Uuid::from_u128(1);
    let records = [record(id.to_string(), json!({}))];
    let keys = write(&fields.open(&database), &records).await.unwrap();
    assert_eq!(keys, [Key::Uuid(id)]);
    assert_eq!(database.last().values[0], id.to_string().as_str());
}
