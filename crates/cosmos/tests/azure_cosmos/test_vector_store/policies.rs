//! A container that is there already.

use agent_framework_core::types::{ErrorKind, Result};
use agent_framework_vectors::{Definition, Field, FieldType, IndexKind};
use serde_json::{Value, json};

use crate::support::Fake;
use crate::support::vectors::{OPTIONS, collection_of, definition, open, store, two_vectors};

/// The service changes the description of the container, and a new store looks at it.
async fn look(definition: Definition, change: impl FnOnce(&mut Value)) -> (Fake, Result<()>) {
    let (fake, _) = collection_of(definition.clone()).await;
    fake.change_spec("items", change);
    let table = open(&store(&fake), definition).unwrap();
    let result = table.ensure_exists().await;
    assert_eq!(fake.creations().len(), 0);
    (fake, result)
}

fn reverse(list: &mut Value) {
    list.as_array_mut().unwrap().reverse();
}

#[tokio::test]
async fn test_policy_path_normalization_and_semantic_defaults() {
    let definition = two_vectors(|field| {
        let options = json!({ "indexing_search_list_size": 100 });
        field
            .index(IndexKind::DiskAnn)
            .provider_option(OPTIONS, options)
    });
    let change = |spec: &mut Value| {
        reverse(&mut spec["vectorEmbeddingPolicy"]["vectorEmbeddings"]);
        let policy = &mut spec["indexingPolicy"];
        policy["excludedPaths"] = json!([
            { "path": "/\"_etag\"/?" },
            { "path": "/\"embedding\"/*" },
            { "path": "/\"otherEmbedding\"/*" },
        ]);
        policy["vectorIndexes"][0]["quantizerType"] = json!("product");
        reverse(&mut policy["vectorIndexes"]);
    };
    look(definition, change).await.1.unwrap();
}

#[tokio::test]
async fn test_quoted_policy_path_does_not_match_nested_path() {
    let definition = Definition::new([
        Field::key("key", FieldType::Text).stored_as("id"),
        Field::data("value", FieldType::Text).stored_as("a/b"),
        Field::vector("vector", 3).stored_as("embedding"),
    ]);
    let change = |spec: &mut Value| {
        let paths = &mut spec["indexingPolicy"]["excludedPaths"];
        assert_eq!(paths[1]["path"], "/\"a/b\"/*");
        paths[1]["path"] = json!("/a/b/*");
    };
    let (_, result) = look(definition.unwrap().named("items"), change).await;
    let error = result.unwrap_err();
    assert!(error.message().contains("exclude all required"), "{error}");
}

#[tokio::test]
async fn test_incompatible_existing_policy() {
    type Change = fn(&mut Value);
    let changes: [(Change, &str); 9] = [
        (
            |spec| spec["partitionKey"]["paths"] = json!(["/tenant"]),
            "partition",
        ),
        (
            |spec| spec["vectorEmbeddingPolicy"] = Value::Null,
            "embedding policy",
        ),
        (
            |spec| spec["vectorEmbeddingPolicy"]["vectorEmbeddings"][0]["dimensions"] = json!(99),
            "embedding policy",
        ),
        (
            |spec| spec["indexingPolicy"]["automatic"] = json!(false),
            "automatic",
        ),
        (
            |spec| spec["indexingPolicy"]["includedPaths"] = json!([]),
            "root path",
        ),
        (
            |spec| spec["indexingPolicy"]["excludedPaths"] = json!([{ "path": "/_etag/?" }]),
            "exclude",
        ),
        (
            |spec| {
                let paths = spec["indexingPolicy"]["excludedPaths"].as_array_mut();
                paths.unwrap().push(json!({ "path": "/content/*" }));
            },
            "must remain indexed",
        ),
        (
            |spec| spec["indexingPolicy"]["vectorIndexes"][0]["type"] = json!("flat"),
            "index type",
        ),
        (
            |spec| {
                spec["indexingPolicy"]["vectorIndexes"][0]["quantizerType"] = json!("spherical");
            },
            "quantizer",
        ),
    ];
    for (change, expected) in changes {
        let (_, result) = look(definition(), change).await;
        let error = result.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(error.message().contains(expected), "{error}");
    }
}
