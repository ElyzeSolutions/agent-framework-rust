//! The life of a collection, and records by key.

use agent_framework_types::ErrorKind;
use agent_framework_vectors::store::{SearchResult, VectorStore};
use agent_framework_vectors::{
    Collection, Definition, Field, FieldType, Filter, GetOptions, List, UpsertOptions,
};

use crate::support::{FakeEmbedder, FakeStore, Record, assert_error, definition};

#[tokio::test]
async fn test_collection_and_search_validate_paging() {
    let store = FakeStore::new();
    let listed = store.records().list(List::new().top(0)).await;
    assert_error(listed, ErrorKind::InvalidValue, "greater than zero");
    assert!(store.seen().lists.is_empty());
}

#[test]
fn test_record_handler_validates_connector_field_types() {
    let definition = Definition::new([Field::key("id", FieldType::Integer)]).unwrap();
    let store = FakeStore::of(definition.clone());
    let opened = Collection::<Record>::open(&store, "records", definition);
    assert_error(opened.map(drop), ErrorKind::InvalidValue, "Key field type");
}

#[tokio::test]
async fn test_collection_empty_upsert_skips_embedding_generation() {
    let embedder = FakeEmbedder::new();
    let store = FakeStore::new();
    let collection = store.records().with_embedder(embedder.clone());
    assert_eq!(collection.upsert(&[]).await.unwrap(), []);
    assert_eq!(embedder.call_count(), 0);
    assert_eq!(store.records().upsert(&[]).await.unwrap(), []);
    assert_eq!(store.seen().upserts, 0);
}

#[tokio::test]
async fn test_collection_crud_preserves_single_and_batch_shapes() {
    let collection = FakeStore::new()
        .records()
        .with_embedder(FakeEmbedder::new());
    collection.ensure_exists().await.unwrap();
    let first = [Record::to_embed("one", "first", "first")];
    let first_keys = collection.upsert(&first).await.unwrap();
    let more = [
        Record::to_embed("two", "second", "second"),
        Record::to_embed("three", "third", "third"),
    ];
    let keys = collection.upsert(&more).await.unwrap();
    assert_eq!(first_keys, ["one".into()]);
    assert_eq!(keys, ["two".into(), "three".into()]);

    let one = collection.get(["one"]).await.unwrap();
    assert_eq!(one, [Record::new("one", "first")]);
    let with_vectors = GetOptions::new().include_vectors();
    let many = collection
        .get_with(["one", "two"], &with_vectors)
        .await
        .unwrap();
    let expected = [
        Record::with_vector("one", "first", &[5.0, 0.5]),
        Record::with_vector("two", "second", &[6.0, 0.5]),
    ];
    assert_eq!(many, expected);
    let listed = collection.list(List::new().top(1)).await.unwrap();
    assert_eq!(listed, [Record::new("one", "first")]);

    collection.delete(["one", "two"]).await.unwrap();
    assert_eq!(collection.get(["one", "two"]).await.unwrap(), []);
}

#[tokio::test]
async fn test_collection_wraps_connector_errors() {
    let store = FakeStore::new();
    store.fail(ErrorKind::Other, "store unavailable");
    let records = [Record::new("one", "hello")];
    let written = store
        .records()
        .upsert_with(&records, &UpsertOptions::keep_vectors())
        .await;
    assert_error(written, ErrorKind::Integration, "store unavailable");
}

#[tokio::test]
async fn test_collection_get_without_keys_lists_records() {
    let collection = FakeStore::new().records();
    assert_eq!(collection.list(List::new()).await.unwrap(), []);
}

/// Keys and a filter together are not possible: `get` takes keys, and `list` takes a filter.
#[tokio::test]
async fn test_collection_get_accepts_filter_as_alternate_retrieval_mode() {
    let store = FakeStore::new();
    let filter = Filter::eq("text", "hello");
    store
        .records()
        .list(List::new().filter(filter))
        .await
        .unwrap();
    let filter = store.seen().lists[0].filter.clone().unwrap();
    let agent_framework_vectors::store::Condition::Field(condition) = filter else {
        panic!("the filter has one field");
    };
    assert_eq!(condition.storage_name(), "body");
    assert_eq!(
        condition.test,
        agent_framework_vectors::store::Test::Eq("hello".into())
    );
}

#[tokio::test]
async fn test_vector_store_collection_lifecycle_helpers() {
    let store = FakeStore::new();
    let collection: Collection<Record> = Collection::open(&store, None, definition()).unwrap();
    let options = agent_framework_types::JsonMap::new();
    assert!(!store.collection_exists("records", &options).await.unwrap());
    collection.ensure_exists().await.unwrap();
    assert!(store.collection_exists("records", &options).await.unwrap());
    store.delete_collection("records", &options).await.unwrap();
    assert!(!store.collection_exists("records", &options).await.unwrap());
}

#[tokio::test]
async fn test_vector_store_context_and_missing_collection_delete() {
    let store = FakeStore::new();
    let options = agent_framework_types::JsonMap::new();
    store.delete_collection("missing", &options).await.unwrap();
    assert!(!store.seen().created);
}

#[test]
fn test_search_response_holds_record_and_score() {
    let record = Record::new("one", "hello");
    let result = SearchResult::new(record.clone(), 0.75);
    assert_eq!(result.record, record);
    assert_eq!(result.score, Some(0.75));
}

#[tokio::test]
async fn test_collection_operation_error_boundaries_and_context_manager() {
    let store = FakeStore::new();
    let collection = store.records();
    let records = [Record::new("one", "hello")];
    let keep = UpsertOptions::keep_vectors();

    store.fail(ErrorKind::Integration, "known upsert failure");
    let written = collection.upsert_with(&records, &keep).await;
    // The error of a store that is already clear stays as it is.
    assert_eq!(written.unwrap_err().message(), "known upsert failure");

    store.seen().upsert_keys = Some(Vec::new());
    let written = collection.upsert_with(&records, &keep).await;
    assert_error(
        written,
        ErrorKind::IntegrationInvalidResponse,
        "Expected 1 upserted keys",
    );

    store.fail(ErrorKind::Other, "get failure");
    let read = collection.get(["one"]).await;
    assert_error(
        read,
        ErrorKind::Integration,
        "records from collection 'records': get failure",
    );
    store.fail(ErrorKind::Integration, "known delete failure");
    let deleted = collection.delete(["one"]).await;
    assert_eq!(deleted.unwrap_err().message(), "known delete failure");
    store.fail(ErrorKind::Other, "delete failure");
    let deleted = collection.delete(["one"]).await;
    assert_error(deleted, ErrorKind::Integration, "delete failure");

    let collection = collection.with_embedder(FakeEmbedder::failing("embedding down"));
    let written = collection
        .upsert(&[Record::to_embed("one", "hello", "embed")])
        .await;
    assert_error(written, ErrorKind::Integration, "embedding down");
}
