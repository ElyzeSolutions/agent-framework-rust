use agent_framework_types::JsonMap;
use agent_framework_vectors::store::VectorStore;
use agent_framework_vectors::{Collection, Field, FieldType, GetOptions};
use serde_json::{Value, json};

use crate::conftest::{Folder, create, definition, open, record, small, start, write};

#[tokio::test]
#[cfg_attr(
    not(feature = "driver"),
    ignore = "needs the feature `driver` and the library of DuckDB"
)]
async fn test_default_database_persists_across_closed_stores() {
    let folder = Folder::new();
    let _entered = folder.enter();
    let file = folder.path("agent-framework.duckdb");
    let store = start().build().unwrap();
    assert!(!file.exists());
    let documents = create(&store, definition()).await;
    let keys = write(&documents, &[record("one", json!({}))]).await;
    assert_eq!(keys.unwrap(), ["one".into()]);
    store.close().await;
    assert!(file.is_file());
    let store = start().build().unwrap();
    let documents = open(&store, definition());
    let read = documents.get(["one"]).await.unwrap();
    assert_eq!(read[0]["text"], "DuckDB stores vectors");
    let vectors = GetOptions::new().include_vectors();
    let read = documents.get_with(["one"], &vectors).await.unwrap();
    assert_eq!(read[0]["embedding"], json!([1.0, 0.0, 0.0]));
    store.close().await;
}

#[tokio::test]
#[cfg_attr(
    not(feature = "driver"),
    ignore = "needs the feature `driver` and the library of DuckDB"
)]
async fn test_lifecycle_and_direct_collection() {
    let folder = Folder::new();
    let options = JsonMap::new();
    let store = folder.store("collections.duckdb");
    let documents = open(&store, definition());
    assert!(!documents.exists().await.unwrap());
    documents.ensure_exists().await.unwrap();
    documents.ensure_exists().await.unwrap();
    assert!(documents.exists().await.unwrap());
    store.close().await;
    let store = folder.store("collections.duckdb");
    let exists = async || {
        store
            .collection_exists("documents", &options)
            .await
            .unwrap()
    };
    assert!(exists().await);
    assert_eq!(
        store.list_collections(&options).await.unwrap(),
        ["documents"]
    );
    store
        .delete_collection("documents", &options)
        .await
        .unwrap();
    assert!(!exists().await);
    store
        .delete_collection("documents", &options)
        .await
        .unwrap();
}

#[tokio::test]
#[cfg_attr(
    not(feature = "driver"),
    ignore = "needs the feature `driver` and the library of DuckDB"
)]
async fn test_store_collection_checks_and_deletion_are_case_insensitive() {
    let folder = Folder::new();
    let options = JsonMap::new();
    let store = folder.store("mixed-case.duckdb");
    create(&store, small("MiXeD", [])).await;
    assert_eq!(store.list_collections(&options).await.unwrap(), ["MiXeD"]);
    assert!(store.collection_exists("mixed", &options).await.unwrap());
    assert!(store.collection_exists("MIXED", &options).await.unwrap());
    store.delete_collection("mIxEd", &options).await.unwrap();
    assert!(!store.collection_exists("MiXeD", &options).await.unwrap());
    let left = store.list_collections(&options).await.unwrap();
    assert_eq!(left, Vec::<String>::new());
}

#[tokio::test]
#[cfg_attr(
    not(feature = "driver"),
    ignore = "needs the feature `driver` and the library of DuckDB"
)]
async fn test_non_ascii_table_existence_matches_duckdb_identifiers() {
    let options = JsonMap::new();
    for (name, same, different) in [("ÄBC", "Äbc", "äbc"), ("äbc", "äBC", "Äbc")] {
        for collation in [None, Some("NOCASE")] {
            let folder = Folder::new();
            let mut builder = folder.builder("unicode.duckdb");
            if let Some(collation) = collation {
                builder = builder.config("default_collation", collation);
            }
            let store = builder.build().unwrap();
            let original = create(&store, small(name, [])).await;
            let opened =
                |name| Collection::<Value>::open(&store, name, small("other", [])).unwrap();
            let there = async |name| store.collection_exists(name, &options).await.unwrap();
            assert!(original.exists().await.unwrap());
            assert!(opened(same).exists().await.unwrap());
            assert!(there(same).await);
            assert!(!opened(different).exists().await.unwrap());
            assert!(!there(different).await);
            store.delete_collection(different, &options).await.unwrap();
            assert!(original.exists().await.unwrap());
            store.delete_collection(same, &options).await.unwrap();
            assert!(!original.exists().await.unwrap());
        }
    }
}

#[tokio::test]
#[cfg_attr(
    not(feature = "driver"),
    ignore = "needs the feature `driver` and the library of DuckDB"
)]
async fn test_non_ascii_columns_are_distinct() {
    let folder = Folder::new();
    let fields = [
        Field::data("first", FieldType::Text).stored_as("Ä"),
        Field::data("second", FieldType::Text).stored_as("ä"),
    ];
    let store = folder.store("unicode-columns.duckdb");
    let rows = create(&store, small("unicode_columns", fields)).await;
    let row = json!({"id": "one", "first": "upper", "second": "lower"});
    rows.upsert(std::slice::from_ref(&row)).await.unwrap();
    assert_eq!(rows.get(["one"]).await.unwrap(), [row]);
}
