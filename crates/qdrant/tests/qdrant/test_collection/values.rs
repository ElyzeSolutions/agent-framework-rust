//! Which values come back as they were.

use std::collections::BTreeMap;

use agent_framework_qdrant::QdrantStore;
use agent_framework_vectors::{
    Collection, Definition, Field, FieldType, GetOptions, Key, Metric, UpsertOptions,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::support::server::Server;
use crate::support::{map, open, write};

#[tokio::test]
async fn test_integer_values_round_trip_for_float_vector_field() {
    let server = Server::new();
    let fields = [
        Field::key("id", FieldType::Integer),
        Field::vector("v", 2).metric(Metric::DotProduct),
    ];
    let table = open(&server.service, "test", Definition::new(fields).unwrap()).unwrap();
    table.ensure_exists().await.unwrap();
    let record = map(json!({"id": 1, "v": [16_777_217, 0]}));
    write(&table, &[record]).await.unwrap();
    let options = GetOptions::new().include_vectors();
    let loaded = table.get_with([1], &options).await.unwrap();
    assert_eq!(loaded, [map(json!({"id": 1, "v": [16_777_216.0, 0.0]}))]);
}

/// A record is any type that serde can write and read.
#[tokio::test]
async fn test_registered_models_and_custom_codecs() {
    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    struct Document {
        key: Uuid,
        text: String,
        #[serde(default)]
        vector: Option<Vec<f32>>,
    }
    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    struct External {
        #[serde(rename = "key")]
        number: i64,
        text: String,
    }
    let server = Server::new();
    let store = QdrantStore::over(server.service.clone());
    let keep = UpsertOptions::keep_vectors();
    let fields = [
        Field::key("key", FieldType::Uuid),
        Field::data("text", FieldType::Text).stored_as("content"),
        Field::vector("vector", 2),
    ];
    let definition = Definition::new(fields).unwrap();
    let table: Collection<Document> = Collection::open(&store, "documents", definition).unwrap();
    table.ensure_exists().await.unwrap();
    let document = Document {
        key: Uuid::new_v4(),
        text: "hi".to_owned(),
        vector: Some(vec![1.0, 0.0]),
    };
    let keys = table
        .upsert_with(std::slice::from_ref(&document), &keep)
        .await
        .unwrap();
    assert_eq!(keys, [Key::Uuid(document.key)]);
    let bare = Document {
        vector: None,
        ..document.clone()
    };
    assert_eq!(table.get([document.key]).await.unwrap(), [bare]);
    let options = GetOptions::new().include_vectors();
    let loaded = table.get_with([document.key], &options).await.unwrap();
    assert_eq!(loaded, [document]);

    let fields = [
        Field::key("key", FieldType::Integer),
        Field::data("text", FieldType::Text),
    ];
    let definition = Definition::new(fields).unwrap();
    let table: Collection<External> = Collection::open(&store, "external", definition).unwrap();
    table.ensure_exists().await.unwrap();
    let external = External {
        number: 7,
        text: "custom".to_owned(),
    };
    table
        .upsert_with(std::slice::from_ref(&external), &keep)
        .await
        .unwrap();
    assert_eq!(table.get([7]).await.unwrap(), [external]);
}

#[tokio::test]
async fn test_tuple_payload_round_trip_and_input_ownership() {
    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Document {
        id: i64,
        tags: (String, String),
        nested: BTreeMap<String, (i64, i64)>,
    }
    let server = Server::new();
    let fields = [
        Field::key("id", FieldType::Integer),
        Field::data("tags", FieldType::list_of(FieldType::Text)),
        Field::data("nested", FieldType::Json),
    ];
    let store = QdrantStore::over(server.service.clone());
    let definition = Definition::new(fields).unwrap();
    let table: Collection<Document> = Collection::open(&store, "test", definition).unwrap();
    table.ensure_exists().await.unwrap();
    let document = Document {
        id: 1,
        tags: ("one".to_owned(), "two".to_owned()),
        nested: [("values".to_owned(), (1, 2))].into(),
    };
    let documents = [document];
    table.upsert(&documents).await.unwrap();
    assert_eq!(table.get([1]).await.unwrap(), documents);
    let expected = json!({"tags": ["one", "two"], "nested": {"values": [1, 2]}});
    assert_eq!(server.payload("test", 1), expected);
}

#[tokio::test]
async fn test_json_objects_arrays_and_array_like_vectors() {
    let server = Server::new();
    let fields = [
        Field::key("id", FieldType::Integer),
        Field::data("data", FieldType::Json),
        Field::vector("v", 2).metric(Metric::DotProduct),
    ];
    let table = open(&server.service, "test", Definition::new(fields).unwrap()).unwrap();
    table.ensure_exists().await.unwrap();
    let data = json!({"nested": [null, true, i64::MAX, "literal'_%*"], "empty": {}});
    let records = [map(json!({"id": 1, "data": data, "v": [1.0, 0.0]}))];
    write(&table, &records).await.unwrap();
    let options = GetOptions::new().include_vectors();
    assert_eq!(table.get_with([1], &options).await.unwrap(), records);
}
