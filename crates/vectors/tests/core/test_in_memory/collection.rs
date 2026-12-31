//! The life of a collection and its records.

use agent_framework_types::ErrorKind;
use agent_framework_vectors::store::VectorStore;
use agent_framework_vectors::{
    Collection, Definition, Field, FieldType, Filter, GetOptions, InMemoryStore, List, Order,
    UpsertOptions,
};
use serde_json::json;

use super::{Document, document_definition, documents, one, query, two, write};
use crate::support::{assert_error, object};

fn with_vectors() -> GetOptions {
    GetOptions::new().include_vectors()
}

#[tokio::test]
async fn test_in_memory_store_shares_collection_state_and_lifecycle() {
    let store = InMemoryStore::new();
    let open = || Collection::<Document>::open(&store, None, document_definition()).unwrap();
    let options = object(json!({}));
    let (first, second) = (open(), open());
    assert!(!first.exists().await.unwrap());
    assert_eq!(store.list_collections(&options).await.unwrap(), [""; 0]);

    first.ensure_exists().await.unwrap();
    write(&first, &[one()]).await.unwrap();
    assert_eq!(
        store.list_collections(&options).await.unwrap(),
        ["documents"]
    );
    let read = second.get_with(["one"], &with_vectors()).await.unwrap();
    assert_eq!(read, [one()]);

    let deleted = store.delete_collection("documents", &options).await;
    deleted.unwrap();
    assert!(!first.exists().await.unwrap());
    let read = second.get(["one"]).await;
    assert_error(read, ErrorKind::Integration, "does not exist");
}

#[test]
fn test_in_memory_store_rejects_conflicting_collection_definitions() {
    let store = InMemoryStore::new();
    Collection::<Document>::open(&store, None, document_definition()).unwrap();
    let fields = [
        Field::key("other_id", FieldType::Text),
        Field::vector("vector", 2),
    ];
    let other = Definition::new(fields).unwrap().named("documents");
    let opened = Collection::<Document>::open(&store, None, other);
    assert_error(
        opened.map(drop),
        ErrorKind::InvalidValue,
        "another definition",
    );
}

#[tokio::test]
async fn test_in_memory_collection_requires_creation() {
    let store = InMemoryStore::new();
    let collection = Collection::<Document>::open(&store, None, document_definition()).unwrap();
    let listed = collection.list(List::new()).await;
    assert_error(listed, ErrorKind::Integration, "does not exist");
}

#[tokio::test]
async fn test_in_memory_crud_listing_ordering_and_defensive_copies() {
    let collection = documents(&[one(), two()]).await;
    let (first, second) = (one().without_vector(), two().without_vector());
    let list = |list: List| {
        let collection = &collection;
        async move { collection.list(list).await.unwrap() }
    };
    let by = |field: &str, order| List::new().order_by(field, order);

    assert_eq!(
        collection.get(["one"]).await.unwrap(),
        std::slice::from_ref(&first)
    );
    let best = list(by("rating", Order::Descending).top(1)).await;
    assert_eq!(best, std::slice::from_ref(&first));
    let last = list(by("rating", Order::Ascending).skip(1).top(1)).await;
    assert_eq!(last, std::slice::from_ref(&first));
    // A record without the value comes last.
    let optional = list(by("optional", Order::Ascending)).await;
    assert_eq!(optional, [first, second]);
    let wrong = collection.list(by("missing", Order::Ascending)).await;
    assert_error(
        wrong,
        ErrorKind::InvalidValue,
        "not part of the vector store definition",
    );

    let mut read = collection
        .get_with(["one"], &with_vectors())
        .await
        .unwrap()
        .remove(0);
    read.vector.as_mut().unwrap()[0] = 99.0;
    let again = collection.get_with(["one"], &with_vectors()).await.unwrap();
    assert_eq!(again, [one()]);

    collection.delete(["one", "missing"]).await.unwrap();
    assert_eq!(collection.get(["one"]).await.unwrap(), []);
}

#[tokio::test]
async fn test_in_memory_get_filters_before_ordering_and_paging() {
    let collection = documents(&[one(), two()]).await;
    let list = List::new()
        .filter(Filter::eq("category", "travel"))
        .order_by("rating", Order::Descending)
        .top(1);
    let found = collection.list(list).await.unwrap();
    assert_eq!(found, [one().without_vector()]);
}

#[tokio::test]
async fn test_in_memory_search_page_is_detached_from_stored_records() {
    for include_vectors in [false, true] {
        let collection = documents(&[one(), two()]).await;
        let page = query().skip(1).top(1);
        let search = if include_vectors {
            page.clone().include_vectors()
        } else {
            page.clone()
        };
        let results = collection.search(search).await.unwrap();
        assert_eq!(results.metadata["in_memory_total_count"], 2);
        let mut found = results.collect().await.unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].score, Some(0.0));
        let record = &mut found[0].record;
        assert_eq!(record.id, "two");
        record.tags.push("changed".to_owned());
        if include_vectors {
            let vector = record.vector.as_mut().unwrap();
            assert_eq!(vector, &[0.0, 1.0]);
            vector[0] = 99.0;
        } else {
            assert_eq!(record.vector, None);
        }

        let read = collection.get_with(["two"], &with_vectors()).await.unwrap();
        assert_eq!(read, [two()]);
        let next = collection.search(page.include_vectors()).await.unwrap();
        assert_eq!(next.collect().await.unwrap()[0].record, two());
    }
}

#[tokio::test]
async fn test_in_memory_generates_missing_string_keys() {
    let fields = [
        Field::key("id", FieldType::Text).auto_generated(),
        Field::data("text", FieldType::Json),
        Field::vector("vector", 2),
    ];
    let definition = Definition::new(fields).unwrap().named("generated-keys");
    let collection = Collection::open(&InMemoryStore::new(), None, definition).unwrap();
    collection.ensure_exists().await.unwrap();
    let record = object(json!({"text": "generated", "vector": [1.0, 0.0]}));
    let options = UpsertOptions::keep_vectors();
    let keys = collection.upsert_with(&[record], &options).await.unwrap();
    assert_eq!(keys.len(), 1);
    let read = collection.get_with(&keys, &with_vectors()).await.unwrap();
    let expected = json!({"id": keys[0].to_json(), "text": "generated", "vector": [1.0, 0.0]});
    assert!(expected["id"].is_string());
    assert_eq!(read, [object(expected)]);
}

#[tokio::test]
async fn test_in_memory_dimension_mismatch_rejects_batch_without_writes() {
    for vector in [vec![], vec![1.0], vec![1.0, 0.0, 0.0]] {
        let collection = documents(&[]).await;
        let length = vector.len();
        let invalid = Document {
            vector: Some(vector),
            ..Document::new("invalid", None)
        };
        let message =
            format!("Record at index 1, vector field 'vector' expects 2 dimensions; got {length}");
        let written = write(&collection, &[one(), invalid]).await;
        assert_error(written, ErrorKind::InvalidValue, &message);
        assert_eq!(collection.list(List::new()).await.unwrap(), []);
    }
}
