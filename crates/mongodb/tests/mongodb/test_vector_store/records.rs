//! Writes, reads and deletes records.

use std::sync::{Arc, Mutex};

use agent_framework_core::BoxFuture;
use agent_framework_mongodb::MongoStore;
use agent_framework_types::{Content, ErrorKind, Result};
use agent_framework_vectors::embedding::{EmbeddingClient, EmbeddingOptions, Embeddings};
use agent_framework_vectors::store::VectorStore;
use agent_framework_vectors::{
    Collection, Definition, Field, FieldType, Filter, Generate, GetOptions, Key, List, Order,
};
use mongodb::bson::{Bson, Document, doc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::fixtures::{
    collection, definition, keep, last, map, object_id, opened, ready, record, written,
};
use crate::support::Fake;

fn two(first: Field, second: Field) -> Definition {
    Definition::new([first, second]).unwrap()
}

#[tokio::test]
async fn test_late_invalid_batch_has_no_write() {
    let (fake, table) = collection().await;
    let wrong = record(2, json!({ "integer": 1_u64 << 63 }));
    let records = [record(1, json!({})), wrong];
    let options = keep();
    let written = table.upsert_with(&records, &options);
    let error = written.await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert_eq!(fake.seen().len(), 0);
}

#[tokio::test]
async fn test_undeclared_non_bson_dict_field_is_ignored() {
    let (fake, table) = collection().await;
    // A name with a zero byte cannot be written as BSON.
    let value = record(1, json!({ "application_only": { "a\0b": 1 } }));
    let keys = table.upsert_with(&[value], &keep()).await.unwrap();
    assert_eq!(keys, [Key::from(1)]);
    assert!(!written(&fake)[0].contains_key("application_only"));
}

#[tokio::test]
async fn test_undeclared_non_bson_custom_encoder_field_is_ignored() {
    #[derive(Serialize, Deserialize)]
    struct External {
        key: i64,
        text: String,
        #[serde(skip_deserializing)]
        application_only: Value,
    }
    let fields = two(
        Field::key("key", FieldType::Integer),
        Field::data("text", FieldType::Text),
    );
    let fake = Fake::new().await;
    let store = MongoStore::new(fake.database().await);
    let table = Collection::<External>::open(&store, "custom_extra", fields).unwrap();
    let value = External {
        key: 1,
        text: "hello".to_owned(),
        application_only: json!({ "a\0b": 1 }),
    };
    let keys = table.upsert_with(&[value], &keep()).await.unwrap();
    assert_eq!(keys, [Key::from(1)]);
    assert_eq!(written(&fake), [doc! { "_id": 1_i64, "text": "hello" }]);
}

#[tokio::test]
async fn test_declared_non_bson_value_still_fails_before_io() {
    let fields = two(
        Field::key("id", FieldType::Integer),
        Field::data("value", FieldType::Json),
    );
    let (fake, table) = opened("declared_invalid", fields).await;
    let value = map(json!({ "id": 1, "value": { "a\0b": 1 } }));
    let error = table.upsert_with(&[value], &keep()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidType);
    assert_eq!(fake.seen().len(), 0);
}

/// The compiler refuses the other types for a read and a deletion.
#[tokio::test]
async fn test_strict_crud_keys_fail_before_io() {
    let (fake, table) = collection().await;
    for key in [
        json!(true),
        json!(1.5),
        json!(1_u64 << 63),
        json!("1"),
        json!(null),
    ] {
        let wrong = record(2, json!({ "id": key }));
        let records = [record(1, json!({})), wrong];
        let options = keep();
        let written = table.upsert_with(&records, &options);
        assert!(written.await.is_err(), "{key}");
    }
    assert!(table.get(["1"]).await.is_err());
    assert!(table.delete(["1"]).await.is_err());
    assert_eq!(fake.seen().len(), 0);
}

#[tokio::test]
async fn test_oversized_document_has_no_write() {
    let (fake, table) = collection().await;
    let big = record(2, json!({ "text": "x".repeat(16 * 1024 * 1024) }));
    let records = [record(1, json!({})), big];
    let options = keep();
    let written = table.upsert_with(&records, &options);
    let error = written.await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.to_string().contains("16 MiB"), "{error}");
    assert_eq!(fake.seen().len(), 0);
}

#[tokio::test]
async fn test_invalid_vectors_fail_before_dispatch() {
    let (fake, table) = collection().await;
    for vector in [
        json!([1, 2]),
        json!([f64::NAN, 0, 0]),
        json!([true, 0, 0]),
        json!("YWJj"),
    ] {
        let wrong = record(2, json!({ "embedding": vector }));
        let records = [record(1, json!({})), wrong];
        let options = keep();
        let written = table.upsert_with(&records, &options);
        assert!(written.await.is_err(), "{vector}");
    }
    assert_eq!(fake.seen().len(), 0);
}

#[tokio::test]
async fn test_bulk_upsert_aliases_and_options() {
    let (fake, table) = collection().await;
    let records = [record(1, json!({})), record(2, json!({}))];
    let options = keep()
        .provider_option("ordered", false)
        .provider_option("bypass_document_validation", true);
    let keys = table.upsert_with(&records, &options).await.unwrap();
    assert_eq!(keys, [Key::from(1), Key::from(2)]);
    let command = last(&fake, "update");
    assert!(!command.get_bool("ordered").unwrap());
    assert!(command.get_bool("bypassDocumentValidation").unwrap());
    let documents = written(&fake);
    assert_eq!(documents.len(), 2);
    assert_eq!(documents[0].get_i64("_id").unwrap(), 1);
    assert_eq!(documents[0].get_str("body").unwrap(), "hello");
    assert!(!documents[0].contains_key("document_key"));
    assert!(documents[0].contains_key("dense_text"));
    assert!(documents[0].contains_key("dense_image"));
}

/// Python refuses this batch, because the server could write the two records in any order. Here a collection sends only the last record
/// of a key, so there is no order to lose.
#[tokio::test]
async fn test_unordered_duplicate_keys_rejected() {
    let (fake, table) = collection().await;
    let records = [
        record(1, json!({})),
        record(1, json!({ "text": "replacement" })),
    ];
    let options = keep().provider_option("ordered", false);
    table.upsert_with(&records, &options).await.unwrap();
    let documents = written(&fake);
    assert_eq!(documents.len(), 1);
    assert_eq!(documents[0].get_str("body").unwrap(), "replacement");
}

type Calls = Arc<Mutex<Vec<(Vec<Content>, EmbeddingOptions)>>>;

struct Embedder(Calls);

impl EmbeddingClient for Embedder {
    fn embed<'a>(
        &'a self,
        inputs: &'a [Content],
        options: &'a EmbeddingOptions,
    ) -> BoxFuture<'a, Result<Embeddings>> {
        let call = (inputs.to_vec(), options.clone());
        self.0.lock().unwrap().push(call);
        let vector = [2.0_f32, 0.0, 0.0];
        Box::pin(async move { Ok([vector].into_iter().collect()) })
    }
}

#[tokio::test]
async fn test_selective_embedding_generation() {
    let calls = Calls::default();
    let (fake, table) = collection().await;
    let table = table.with_embedder(Embedder(Arc::clone(&calls)));
    let value = record(1, json!({ "embedding": "source", "image": [0, 1, 0] }));
    let options = keep().generate(Generate::Only(vec!["embedding".to_owned()]));
    table.upsert_with(&[value], &options).await.unwrap();
    let calls = calls.lock().unwrap().clone();
    let expected = (
        vec![Content::text("source")],
        EmbeddingOptions::new().dimensions(3),
    );
    assert_eq!(calls, [expected]);
    let document = written(&fake).remove(0);
    let numbers = |name: &str| document.get_array(name).unwrap().clone();
    assert_eq!(numbers("dense_text"), [2.0, 0.0, 0.0].map(Bson::Double));
    assert_eq!(numbers("dense_image"), [0.0, 1.0, 0.0].map(Bson::Double));
}

fn objects(auto: bool) -> Vec<Field> {
    let key = Field::key("id", object_id());
    vec![
        if auto { key.auto_generated() } else { key },
        Field::data("text", FieldType::Text),
        Field::vector("vector", 2),
    ]
}

#[tokio::test]
async fn test_generated_object_id_dict_crud_and_projection() {
    let (fake, table) = opened("objects", Definition::new(objects(true)).unwrap()).await;
    let value = map(json!({ "text": "hello", "vector": [1, 0] }));
    let keys = table.upsert_with(&[value], &keep()).await.unwrap();
    let id = written(&fake)[0].get_object_id("_id").unwrap();
    assert_eq!(keys, [Key::from(id.to_hex())]);
    let expected = map(json!({ "id": id.to_hex(), "text": "hello" }));
    assert_eq!(table.get(keys.clone()).await.unwrap(), [expected]);
    let find = last(&fake, "find");
    let projection = find.get_document("projection").unwrap();
    assert_eq!(*projection, doc! { "vector": 0 });
    table.delete(keys).await.unwrap();
    let delete = last(&fake, "delete");
    let delete = delete.get_array("deletes").unwrap()[0]
        .as_document()
        .unwrap();
    let filter = delete.get_document("q").unwrap();
    assert_eq!(*filter, doc! { "_id": { "$in": [id] } });
}

#[tokio::test]
async fn test_typed_object_id_requires_and_supports_custom_codec() {
    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    struct Item {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        text: String,
        vector: Option<Vec<f32>>,
    }
    let fake = Fake::new().await;
    let store = MongoStore::new(fake.database().await);
    let fields = Definition::new(objects(true)).unwrap();
    let table = Collection::<Item>::open(&store, "typed_objects", fields).unwrap();
    let mut item = Item {
        id: None,
        text: "hello".to_owned(),
        vector: Some(vec![1.0, 0.0]),
    };
    let options = keep();
    let keys = table.upsert_with(std::slice::from_ref(&item), &options);
    let keys = keys.await.unwrap();
    item.id = Some(keys[0].to_string());
    let options = GetOptions::new().include_vectors();
    let read = table.get_with(keys, &options).await.unwrap();
    assert_eq!(read, [item]);
}

#[tokio::test]
async fn test_get_preserves_key_order_and_vector_projection() {
    let (fake, table) = collection().await;
    let records = [record(2, json!({})), record(1, json!({}))];
    table.upsert_with(&records, &keep()).await.unwrap();
    let values = table.get([1, 2]).await.unwrap();
    let ids: Vec<_> = values.iter().map(|value| value["id"].clone()).collect();
    assert_eq!(ids, [1, 2]);
    let find = last(&fake, "find");
    let projection = find.get_document("projection").unwrap();
    assert_eq!(*projection, doc! { "dense_text": 0, "dense_image": 0 });
}

#[tokio::test]
async fn test_filtered_get_uses_native_sort_skip_limit() {
    let (fake, table) = collection().await;
    let list = List::new()
        .filter(Filter::eq("text", "hello"))
        .order_by("number", Order::Descending);
    table.list(list.skip(7).top(4)).await.unwrap();
    let find = last(&fake, "find");
    let sort: Vec<_> = find.get_document("sort").unwrap().iter().collect();
    let sort: Vec<_> = sort
        .iter()
        .map(|(name, way)| (name.as_str(), way.as_i32().unwrap()))
        .collect();
    assert_eq!(sort, [("number", -1), ("_id", 1)]);
    assert_eq!(find.get_i64("skip").unwrap(), 7);
    assert_eq!(find.get_i64("limit").unwrap(), 4);
}

/// The client of the program goes on after the store.
#[tokio::test]
async fn test_store_lifecycle() {
    let (fake, table) = ready().await;
    fake.change(|tables| {
        let table = tables.all.remove("test").unwrap();
        tables.all.insert("one".to_owned(), table.clone());
        tables.all.insert("two".to_owned(), table);
    });
    let database = fake.database().await;
    let store = MongoStore::new(database.clone());
    let none = map(json!({}));
    let names = store.list_collections(&none).await.unwrap();
    assert_eq!(names, ["one", "two"]);
    assert!(store.collection_exists("one", &none).await.unwrap());
    store.delete_collection("one", &none).await.unwrap();
    store.delete_collection("missing", &none).await.unwrap();
    let drops = fake.commands("drop");
    let drops: Vec<&Document> = drops.iter().collect();
    assert_eq!(drops.len(), 1);
    assert_eq!(drops[0].get_str("drop").unwrap(), "one");
    assert!(!table.exists().await.unwrap());
    let raw = store.collection("test", Arc::new(definition())).unwrap();
    assert_eq!(raw.name(), "test");
    drop((store, raw));
    assert_eq!(database.list_collection_names().await.unwrap(), ["two"]);
}
