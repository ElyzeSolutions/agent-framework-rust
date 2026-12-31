//! What a definition must look like.

use agent_framework_types::ErrorKind;
use agent_framework_vectors::{Definition, Field, FieldType, IndexKind, Metric};
use serde_json::json;

use crate::fixtures::{Fields, collection, definition, keep, open, opened, record, written};

#[tokio::test]
async fn test_model_supports_multiple_vectors_and_aliases() {
    let fields = Fields {
        second_vector: true,
        ..Fields::default()
    };
    let (_fake, table) = opened(fields.build().unwrap()).await;
    let vectors = table.definition().vectors();
    let names: Vec<_> = vectors.map(|(field, _)| field.storage_name()).collect();
    assert_eq!(names, ["contentVector", "titleVector"]);
}

#[tokio::test]
async fn test_reserved_score_alias_rejected() {
    let fields = definition().fields().to_vec().into_iter();
    let fields = fields.map(|field| match field.name() {
        "text" => field.stored_as("_af_documentdb_score"),
        _ => field,
    });
    let definition = Definition::new(fields).unwrap().named("documents");
    let error = open(definition).await.1.map(drop).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.to_string().contains("reserved"), "{error}");
}

/// The compiler refuses `True` as the number of dimensions.
#[tokio::test]
async fn test_model_capabilities_rejected_before_io() {
    let key = |key| Fields {
        key,
        ..Fields::default()
    };
    let dimensions = |dimensions| Fields {
        dimensions,
        ..Fields::default()
    };
    let metric = |metric| Fields {
        metric,
        ..Fields::default()
    };
    let options = |index, options| Fields {
        index,
        options,
        ..Fields::default()
    };
    let ivf = IndexKind::IvfFlat;
    for (place, fields) in [
        key(Field::key("id", FieldType::Text).auto_generated()),
        key(Field::key("id", FieldType::Uuid)),
        dimensions(0),
        dimensions(2001),
        Fields::index(IndexKind::Flat),
        metric(Metric::CosineDistance),
        metric(Metric::Hamming),
        options(ivf.clone(), json!({ "unknown": 1 })),
        options(ivf.clone(), json!({ "num_lists": 0 })),
        options(ivf.clone(), json!({ "m": 16 })),
        options(ivf, json!("text")),
        options(IndexKind::Hnsw, json!({ "m": 101 })),
        options(IndexKind::Hnsw, json!({ "m": 40, "ef_construction": 64 })),
        options(IndexKind::Hnsw, json!({ "num_lists": 1 })),
        options(IndexKind::DiskAnn, json!({ "max_degree": 19 })),
        options(IndexKind::DiskAnn, json!({ "l_build": 501 })),
    ]
    .into_iter()
    .enumerate()
    {
        // The definition can refuse it before the store does.
        let Ok(definition) = fields.build() else {
            continue;
        };
        let (fake, table) = open(definition).await;
        let kind = table.map(drop).unwrap_err().kind();
        let is_known = matches!(kind, ErrorKind::InvalidValue | ErrorKind::Unsupported);
        assert!(is_known, "{place} {kind:?}");
        assert_eq!(fake.seen().len(), 0);
    }
}

#[tokio::test]
async fn test_key_and_data_storage_names_are_mapped() {
    let (fake, table) = collection().await;
    let value = record("one", json!({}));
    let records = [value];
    table.upsert_with(&records, &keep()).await.unwrap();
    let stored = written(&fake).remove(0);
    assert_eq!(stored.get_str("_id").unwrap(), "one");
    assert!(!stored.contains_key("record_id"));
    assert_eq!(stored.get_str("body").unwrap(), "Azure DocumentDB");
    assert_eq!(table.get(["one"]).await.unwrap()[0]["id"], "one");
}
