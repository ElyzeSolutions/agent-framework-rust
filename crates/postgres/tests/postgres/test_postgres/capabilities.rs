//! What the store refuses before it asks the server.

use std::sync::Arc;

use agent_framework_postgres::PostgresStore;
use agent_framework_sql::SqlValue;
use agent_framework_sql::testing::FakeDatabase;
use agent_framework_types::ErrorKind;
use agent_framework_vectors::{
    Collection, Definition, Element, Field, FieldType, IndexKind, Metric, UpsertOptions,
};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::conftest::{Shape, store};

#[test]
fn test_identifier_rejects_truncation_and_nul() {
    let database = FakeDatabase::default();
    for name in ["", "x\0y", &"a".repeat(64), &"\u{e9}".repeat(32)] {
        let builder = PostgresStore::builder().database(Arc::new(database.clone()));
        let error = builder.schema(name).build().err().unwrap();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        let definition = Shape::default().definition();
        let opened = Collection::<Value>::open(&store(&database), name, definition);
        assert_eq!(opened.err().unwrap().kind(), ErrorKind::InvalidValue);
        let fields = [
            Field::key("id", FieldType::Text),
            Field::data("text", FieldType::Text).stored_as(name),
        ];
        let definition = Definition::new(fields).unwrap();
        assert!(Collection::<Value>::open(&store(&database), "a", definition).is_err());
    }
}

#[test]
fn test_client_configuration_rejected() {
    use agent_framework_core::Environment;
    let builder = || PostgresStore::builder().environment(Environment::empty());
    let missing = builder().build().err().unwrap();
    assert!(missing.to_string().contains("connection_string"));
    let empty = builder().connection_string("").build().err().unwrap();
    assert_eq!(empty.kind(), ErrorKind::InvalidValue);
}

#[test]
fn test_model_capabilities_rejected_before_io() {
    use IndexKind::{Hnsw, IvfFlat};
    let base = Shape::default;
    let hnsw = |options| Shape {
        index: Hnsw,
        options,
        ..base()
    };
    let ivf = |options| Shape {
        index: IvfFlat,
        options,
        ..base()
    };
    let plain = |options| Shape { options, ..base() };
    let shapes = [
        Shape {
            dimensions: 2001,
            ..hnsw(vec![])
        },
        Shape {
            dimensions: 4001,
            ..hnsw(vec![("postgres.vector_type", json!("halfvec"))])
        },
        Shape {
            dimensions: 16_001,
            ..base()
        },
        Shape {
            metric: Metric::Manhattan,
            ..ivf(vec![])
        },
        Shape {
            index: "untrusted); DROP TABLE x".into(),
            ..base()
        },
        Shape {
            metric: Metric::Hamming,
            ..base()
        },
        Shape {
            metric: Metric::EuclideanSquaredDistance,
            ..base()
        },
        plain(vec![("postgres.vector_type", json!("sparsevec"))]),
        plain(vec![("postgres.typo", json!(true))]),
        hnsw(vec![("postgres.m", json!("16); DROP TABLE x"))]),
        hnsw(vec![
            ("postgres.m", json!(40)),
            ("postgres.ef_construction", json!(64)),
        ]),
        ivf(vec![("postgres.lists", json!(false))]),
    ];
    let database = FakeDatabase::default();
    for (number, shape) in shapes.into_iter().enumerate() {
        let opened = Collection::<Value>::open(&store(&database), None, shape.definition());
        let kind = opened.err().unwrap().kind();
        let is_refused = matches!(kind, ErrorKind::InvalidValue | ErrorKind::Unsupported);
        assert!(is_refused, "{number}: {kind:?}");
    }
    assert_eq!(database.events(), Vec::new());
}

#[test]
fn test_vector_type_capabilities_rejected_before_client_creation() {
    let database = FakeDatabase::default();
    for element in [Element::Int64, Element::Float64] {
        for storage in [None, Some("vector"), Some("halfvec")] {
            let options = storage.map(|name| ("postgres.vector_type", json!(name)));
            let shape = Shape {
                element: element.clone(),
                options: options.into_iter().collect(),
                ..Shape::default()
            };
            let opened = Collection::<Value>::open(&store(&database), None, shape.definition());
            let error = opened.err().unwrap();
            assert_eq!(error.kind(), ErrorKind::InvalidValue);
            assert!(error.to_string().contains(element.as_str()), "{error}");
        }
    }
    assert_eq!(database.events(), Vec::new());
}

#[tokio::test]
async fn test_value_adaptation_and_fulltext_rejection() {
    let database = FakeDatabase::default();
    let fields = [
        Field::key("id", FieldType::Uuid),
        Field::data("at", FieldType::DateTime),
        Field::vector("vector", 3),
    ];
    let definition = Definition::new(fields).unwrap();
    let items = Collection::<Value>::open(&store(&database), "items", definition).unwrap();
    let id = Uuid::from_u128(1);
    let write = async |at: &str, vector: Value| {
        let records = [json!({"id": id.to_string(), "at": at, "vector": vector})];
        items
            .upsert_with(&records, &UpsertOptions::keep_vectors())
            .await
    };
    let _ = write("1970-01-01T00:00:01Z", Value::Null).await;
    let values = database.last().values;
    assert_eq!(
        values,
        [
            SqlValue::Uuid(id),
            SqlValue::DateTime(1_000_000),
            SqlValue::Null
        ]
    );
    database.clear();
    assert!(
        write("1970-01-01T00:00:01Z", json!("not a dense vector"))
            .await
            .is_err()
    );
    assert!(write("2026-01-01T00:00:00", Value::Null).await.is_err());
    assert_eq!(database.events(), Vec::new());

    let fields = [
        Field::key("id", FieldType::Text),
        Field::data("text", FieldType::Text).full_text_indexed(),
    ];
    let definition = Definition::new(fields).unwrap();
    let opened = Collection::<Value>::open(&store(&database), "data", definition);
    assert_eq!(opened.err().unwrap().kind(), ErrorKind::Unsupported);
}
