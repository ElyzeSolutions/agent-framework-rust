//! Reads records.

use agent_framework_documentdb::DocumentDbStore;
use agent_framework_types::{ErrorKind, JsonMap};
use agent_framework_vectors::store::VectorStore;
use agent_framework_vectors::{Definition, Field, FieldType, Filter, GetOptions, List};
use mongodb::bson::oid::ObjectId;
use mongodb::bson::{Document, doc};
use serde_json::{Value, json};

use crate::fixtures::{Fields, collection, find, keep, last, near, opened, page, ready, record};
use crate::support::Trouble;

fn ids(records: &[JsonMap]) -> Vec<&Value> {
    records.iter().map(|record| &record["id"]).collect()
}

#[tokio::test]
async fn test_get_returns_plain_ints_for_bson_int64_values() {
    for big in [1_i64 << 40, i64::MIN, i64::MAX] {
        let (fake, table) = opened(Fields::numbers().build().unwrap()).await;
        let changes = json!({ "number": big, "tags": [big, [big], { "nested": [big] }] });
        let written = [record(big, changes)];
        table.upsert_with(&written, &keep()).await.unwrap();
        let options = GetOptions::new().include_vectors();
        let read = table.get_with([big], &options).await.unwrap();
        assert_eq!(read, written);
        table.upsert_with(&read, &keep()).await.unwrap();
        assert_eq!(fake.commands("update").len(), 2);
    }
}

#[tokio::test]
async fn test_raw_bson_documents_return_plain_nested_ints_for_read_and_upsert() {
    let (big, minimum, maximum) = (1_i64 << 40, i64::MIN, i64::MAX);
    let fields = Fields::numbers().build().unwrap();
    let more = Field::data("attributes", FieldType::Json);
    let fields = fields.fields().iter().cloned().chain([more]);
    let definition = Definition::new(fields).unwrap().named("documents");
    let (fake, table) = ready(definition).await;
    let item = doc! { "items": [big, { "minimum": minimum, "maximum": maximum }, false] };
    let document = doc! {
        "_id": big,
        "body": "x",
        "category": "db",
        "number": minimum,
        "ratio": 1.0,
        "flag": true,
        "tags": [item, [big]],
        "attributes": { "count": big, "deep": [{ "maximum": maximum }], "small": 7, "flag": true },
        "contentVector": [1.0, 0.0, 0.0],
    };
    let expected = json!({
        "id": big,
        "text": "x",
        "category": "db",
        "number": minimum,
        "ratio": 1.0,
        "flag": true,
        "tags": [{ "items": [big, { "minimum": minimum, "maximum": maximum }, false] }, [big]],
        "attributes": { "count": big, "deep": [{ "maximum": maximum }], "small": 7, "flag": true },
        "embedding": [1.0, 0.0, 0.0],
    });
    fake.trouble("find", Trouble::Answer(page(vec![document.clone()])));
    let options = GetOptions::new().include_vectors();
    let read = table.get_with([big], &options).await.unwrap();
    assert_eq!(json!(read[0]), expected);

    let mut scored = document;
    scored.insert("_af_documentdb_score", 0.9);
    fake.trouble("aggregate", Trouble::Answer(page(vec![scored])));
    let found = find(&table, near().include_vectors()).await.unwrap();
    assert_eq!(json!(found[0].record), expected);
    table.upsert_with(&read, &keep()).await.unwrap();
}

#[tokio::test]
async fn test_object_id_response_is_not_implicitly_encoded() {
    let (fake, table) = collection().await;
    let document = doc! { "_id": ObjectId::new() };
    fake.trouble("find", Trouble::Answer(page(vec![document])));
    let error = table.list(List::new()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
}

/// The list has the order of the keys, so that the pages fit together. Python sends no order.
#[tokio::test]
async fn test_filtered_get_uses_prepared_filter_and_server_paging() {
    let (fake, table) = collection().await;
    let records = ["b", "c", "a"].map(|id| record(id, json!({})));
    table.upsert_with(&records, &keep()).await.unwrap();
    let list = List::new().filter(Filter::eq("category", "database"));
    let found = table.list(list.skip(1).top(1)).await.unwrap();
    assert_eq!(ids(&found), ["b"]);
    let command = last(&fake, "find");
    let part = |name: &str| command.get_document(name).unwrap().clone();
    assert_eq!(part("filter"), doc! { "category": { "$eq": "database" } });
    assert_eq!(part("sort"), doc! { "_id": 1 });
    assert_eq!(command.get_i64("skip").unwrap(), 1);
    assert_eq!(command.get_i64("limit").unwrap(), 1);
}

#[tokio::test]
async fn test_key_get_preserves_input_order_and_omits_missing() {
    let (_fake, table) = collection().await;
    let records = ["two", "one"].map(|id| record(id, json!({})));
    table.upsert_with(&records, &keep()).await.unwrap();
    let found = table.get(["one", "missing", "two", "one"]).await.unwrap();
    assert_eq!(ids(&found), ["one", "two", "one"]);
}

#[tokio::test]
async fn test_store_lifecycle_is_database_scoped() {
    let (fake, _table) = ready(crate::fixtures::definition()).await;
    let store = DocumentDbStore::new(fake.database().await);
    let none = JsonMap::new();
    let names = store.list_collections(&none).await.unwrap();
    assert_eq!(names, ["documents"]);
    let exists = store.collection_exists("documents", &none).await;
    assert!(exists.unwrap());
    let deleted = store.delete_collection("documents", &none).await;
    deleted.unwrap();
    let drops: Vec<Document> = fake.commands("drop");
    assert_eq!(drops.len(), 1);
    assert_eq!(drops[0].get_str("drop").unwrap(), "documents");
    assert_eq!(drops[0].get_str("$db").unwrap(), "vectors");
}
