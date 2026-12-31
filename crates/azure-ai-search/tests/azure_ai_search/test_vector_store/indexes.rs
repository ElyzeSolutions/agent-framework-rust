//! Making and deleting indexes and aliases.

use agent_framework_azure_ai_search::IndexOptions;
use agent_framework_types::{ErrorKind, JsonMap};
use agent_framework_vectors::store::VectorStore;
use agent_framework_vectors::testing::{Answer, FakeService, Seen};
use serde_json::json;

use crate::support::{definition, open, store};

fn status(status: u16) -> Answer {
    Answer::Json(status, json!({}))
}

#[tokio::test]
async fn test_lifecycle_and_alias_safety() {
    let service = FakeService::in_order(vec![
        status(404),
        // The first program makes the index.
        status(404),
        status(201),
        // Another program is faster.
        status(404),
        status(409),
        // The index is there.
        status(200),
        // Nothing to delete.
        status(404),
        status(403),
        status(200),
    ]);
    let table = open(&store(&service), definition()).unwrap();
    assert!(!table.exists().await.unwrap());
    table.ensure_exists().await.unwrap();
    table.ensure_exists().await.unwrap();
    table.ensure_exists().await.unwrap();
    assert_eq!(service.find("POST", "indexes").len(), 2);
    table.ensure_deleted().await.unwrap();
    let error = table.exists().await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidAuth);

    let alias = store(&service).with_index_options(IndexOptions::new().alias());
    let alias = open(&alias, definition()).unwrap();
    service.forget();
    for result in [alias.ensure_deleted().await, alias.ensure_exists().await] {
        let error = result.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Unsupported);
        assert!(error.message().contains("alias"), "{error}");
    }
    assert!(service.seen().is_empty());
    assert!(alias.exists().await.unwrap());
    assert_eq!(service.seen()[0].line(), "GET aliases('test-index')");
}

#[tokio::test]
async fn test_store_alias_administration_and_listing() {
    let service = FakeService::in_order(vec![
        Answer::Json(
            200,
            json!({ "value": [{ "name": "first" }, { "name": "second" }] }),
        ),
        status(201),
        status(204),
    ]);
    let store = store(&service);
    let names = store.list_collections(&JsonMap::new()).await.unwrap();
    assert_eq!(names, ["first", "second"]);
    store
        .create_or_update_alias("live", "next-index")
        .await
        .unwrap();
    store.delete_alias("live").await.unwrap();
    let seen = service.seen();
    let lines: Vec<_> = seen.iter().map(Seen::line).collect();
    assert_eq!(
        lines,
        [
            "GET indexes",
            "PUT aliases('live')",
            "DELETE aliases('live')"
        ]
    );
    assert_eq!(seen[0].param("$select"), Some("name"));
    let alias = json!({ "name": "live", "indexes": ["next-index"] });
    assert_eq!(seen[1].body, alias);
}

/// The store sends the delete at once: "not there" is a good answer to it.
#[tokio::test]
async fn test_store_absent_delete_and_closed_admin() {
    let service = FakeService::new(|_| status(404));
    let store = store(&service);
    let options = JsonMap::new();
    store.delete_collection("absent", &options).await.unwrap();
    store.delete_alias("absent").await.unwrap();
    assert!(!store.collection_exists("absent", &options).await.unwrap());
    let lines: Vec<_> = service.seen().iter().map(Seen::line).collect();
    assert_eq!(
        lines,
        [
            "DELETE indexes('absent')",
            "DELETE aliases('absent')",
            "GET indexes('absent')"
        ]
    );
}
