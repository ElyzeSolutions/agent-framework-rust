//! Writes, reads and searches records on a server.

use agent_framework_core::BoxFuture;
use agent_framework_qdrant::QdrantStore;
use agent_framework_types::{Content, ErrorKind, JsonMap, Result};
use agent_framework_vectors::embedding::{EmbeddingClient, EmbeddingOptions, Embeddings};
use agent_framework_vectors::store::VectorStore;
use agent_framework_vectors::{
    Definition, Field, FieldType, Generate, GetOptions, IndexKind, List, Metric, Order, Search,
    UpsertOptions,
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

use crate::support::server::Server;
use crate::support::{
    NONE, Table, definition, find, found_ids, ids, map, open, record, records, status, write,
};

async fn made(definition: Definition) -> (Server, Table) {
    let server = Server::new();
    let table = open(&server.service, "test", definition).unwrap();
    table.ensure_exists().await.unwrap();
    (server, table)
}

fn with_vectors() -> GetOptions {
    GetOptions::new().include_vectors()
}

#[tokio::test]
async fn test_lifecycle_crud_aliases_vectors() {
    let server = Server::new();
    let store = QdrantStore::over(server.service.clone());
    let table = open(&server.service, "test", definition()).unwrap();
    let none = JsonMap::new();
    assert!(!table.exists().await.unwrap());
    assert_eq!(table.get(Vec::<i64>::new()).await.unwrap(), NONE);
    assert_eq!(write(&table, &NONE).await.unwrap(), Vec::<Value>::new());
    table.delete(Vec::<i64>::new()).await.unwrap();
    table.ensure_deleted().await.unwrap();
    table.ensure_exists().await.unwrap();
    table.ensure_exists().await.unwrap();
    assert!(store.collection_exists("test", &none).await.unwrap());
    assert_eq!(store.list_collections(&none).await.unwrap(), ["test"]);
    assert_eq!(table.list(List::new()).await.unwrap(), NONE);
    let found = find(&table, Search::vector([1.0, 0.0, 0.0])).await;
    assert_eq!(found.unwrap(), []);

    let hostile = json!({"text": "' OR 1=1; [x] \\\\ \"* % _"});
    let values = [record(1, json!({})), record(2, hostile)];
    assert_eq!(write(&table, &values).await.unwrap(), [1, 2]);
    let loaded = table.get_with([1, 2, 999], &with_vectors()).await.unwrap();
    assert_eq!(loaded, values);
    for loaded in table.get([1, 2]).await.unwrap() {
        assert!(!loaded.contains_key("embedding") && !loaded.contains_key("image"));
    }
    let payload = server.payload("test", 1);
    assert!(payload.get("body").is_some());
    assert!(payload.get("text").is_none() && payload.get("point_key").is_none());
    assert_eq!(
        server.vector_names("test", 1),
        ["dense_image", "dense_text"]
    );

    let replacement = record(1, json!({"text": "replacement"}));
    write(&table, &[replacement]).await.unwrap();
    assert_eq!(table.get([1]).await.unwrap()[0]["text"], "replacement");
    table.delete([1, 999]).await.unwrap();
    assert_eq!(table.get([1]).await.unwrap(), NONE);
    let options = map(json!({"timeout": 10}));
    store.delete_collection("test", &options).await.unwrap();
    store.delete_collection("test", &none).await.unwrap();
    assert!(!table.exists().await.unwrap());
}

#[tokio::test]
async fn test_multiple_vectors_search_and_paging() {
    let (_server, table) = made(definition()).await;
    let values = [
        record(1, json!({"embedding": [3, 0, 0], "image": [0, 1, 0]})),
        record(2, json!({"embedding": [2, 0, 0], "image": [0, 2, 0]})),
        record(3, json!({"embedding": [1, 0, 0], "image": [0, 3, 0]})),
    ];
    write(&table, &values).await.unwrap();
    let search = Search::vector([1.0, 0.0, 0.0])
        .top(2)
        .skip(1)
        .include_vectors();
    let first = find(&table, search).await.unwrap();
    assert_eq!(found_ids(&first), [2, 3]);
    assert_eq!([first[0].score, first[1].score], [Some(2.0), Some(1.0)]);
    assert_eq!(first[0].record["embedding"], json!([2.0, 0.0, 0.0]));

    let image = || Search::vector([0.0, 1.0, 0.0]);
    let search = image().vector_field("image").score_threshold(2.5);
    let second = find(&table, search).await.unwrap();
    assert_eq!(found_ids(&second), [3]);
    assert!(!second[0].record.contains_key("image"));
    let search = image().vector_field("dense_image").top(1);
    assert_eq!(found_ids(&find(&table, search).await.unwrap()), [3]);

    let page = table.list(List::new().top(1).skip(1)).await.unwrap();
    assert_eq!(ids(&page), [2]);
    let page = table.list(List::new().top(5).skip(999)).await.unwrap();
    assert_eq!(page, NONE);
    let list = List::new().order_by("number", Order::Descending);
    let error = table.list(list.top(1).skip(1)).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Unsupported);
    let search = Search::vector([1.0, 0.0, 0.0]).vector_field("unknown");
    let error = find(&table, search).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
}

#[tokio::test]
async fn test_native_metrics_and_threshold_direction() {
    for (metric, threshold, expected) in [
        (Metric::Default, 0.9, 1.0),
        (Metric::CosineSimilarity, 0.9, 1.0),
        (Metric::DotProduct, 1.5, 2.0),
        (Metric::EuclideanDistance, 1.1, 1.0),
        (Metric::Manhattan, 1.1, 1.0),
    ] {
        let vector = Field::vector("v", 3)
            .metric(metric.clone())
            .index(IndexKind::Flat);
        let fields = [Field::key("id", FieldType::Integer), vector];
        let (_server, table) = made(Definition::new(fields).unwrap()).await;
        let values = [
            json!({"id": 1, "v": [2, 0, 0]}),
            json!({"id": 2, "v": [-3, 0, 0]}),
        ];
        write(&table, &values.map(map)).await.unwrap();
        let search = Search::vector([1.0, 0.0, 0.0]).score_threshold(threshold);
        let found = find(&table, search).await.unwrap();
        assert_eq!(found_ids(&found), [1], "{metric:?}");
        assert!((found[0].score.unwrap() - expected).abs() < 1e-6);
    }
}

/// A key of this framework has a sign, so the biggest one is smaller than in Python.
#[tokio::test]
async fn test_key_types_and_limits() {
    let uuids = [Uuid::new_v4().to_string(), Uuid::new_v4().to_string()];
    for (ty, keys) in [
        (FieldType::Integer, json!([0, i64::MAX])),
        (FieldType::Text, json!(uuids)),
        (FieldType::Uuid, json!(uuids)),
    ] {
        let definition = Definition::new([
            Field::key("key", ty.clone()).stored_as("physical_key"),
            Field::data("text", FieldType::Text),
        ]);
        let (_server, table) = made(definition.unwrap()).await;
        let records = keys.as_array().unwrap().iter();
        let records: Vec<_> = records
            .map(|key| map(json!({"key": key, "text": "test"})))
            .collect();
        assert_eq!(json!(write(&table, &records).await.unwrap()), keys);
        let keys = table
            .upsert_with(&records, &UpsertOptions::keep_vectors())
            .await
            .unwrap();
        assert_eq!(table.get(keys.clone()).await.unwrap(), records);
        table.delete(keys).await.unwrap();
        assert_eq!(table.list(List::new()).await.unwrap(), NONE);
    }
}

type Asked = (String, Option<usize>);

/// Every text has the vector `[2, 0, 0]`. It keeps the texts.
#[derive(Clone, Default)]
struct Embedder(Arc<Mutex<Vec<Asked>>>);

impl EmbeddingClient for Embedder {
    fn embed<'a>(
        &'a self,
        inputs: &'a [Content],
        options: &'a EmbeddingOptions,
    ) -> BoxFuture<'a, Result<Embeddings>> {
        let texts = inputs
            .iter()
            .map(|input| input.as_text().unwrap().to_owned());
        let texts = texts.map(|text| (text, options.dimensions));
        self.0.lock().unwrap().extend(texts);
        let vectors = inputs.iter().map(|_| [2.0_f32, 0.0, 0.0]).collect();
        Box::pin(std::future::ready(Ok(vectors)))
    }
}

#[tokio::test]
async fn test_missing_vectors_and_selective_embeddings() {
    let (_server, table) = made(definition()).await;
    let embedder = Embedder::default();
    let table = table.with_embedder(embedder.clone());
    let value = record(1, json!({"embedding": "source text", "image": null}));
    let only = Generate::Only(vec!["embedding".to_owned()]);
    let options = UpsertOptions::new().generate(only);
    table.upsert_with(&[value], &options).await.unwrap();
    let loaded = table.get_with([1], &with_vectors()).await.unwrap();
    assert_eq!(loaded[0]["embedding"], json!([2.0, 0.0, 0.0]));
    assert_eq!(loaded[0]["image"], Value::Null);
    let found = find(&table, Search::text("query").top(1)).await.unwrap();
    assert_eq!(found.len(), 1);
    let expected = ["source text", "query"].map(|text| (text.to_owned(), Some(3)));
    assert_eq!(*embedder.0.lock().unwrap(), expected);
}

#[tokio::test]
async fn test_large_batch_multi_1536_vectors() {
    let vector = |name| Field::vector(name, 1536).metric(Metric::DotProduct);
    let fields = [
        Field::key("id", FieldType::Integer),
        vector("text"),
        vector("image"),
    ];
    let (server, table) = made(Definition::new(fields).unwrap()).await;
    let unit = |place: usize, size: usize| {
        let mut vector = vec![0; 1536];
        vector[place] = size;
        vector
    };
    let values =
        (0..1000).map(|id| map(json!({"id": id, "text": unit(0, id + 1), "image": unit(1, 1)})));
    let values: Vec<_> = values.collect();
    let all: Vec<i64> = (0..1000).collect();
    assert_eq!(write(&table, &values).await.unwrap(), all);
    assert_eq!(server.service.find("PUT", "/points").len(), 4);
    assert_eq!(table.get(all.clone()).await.unwrap().len(), 1000);
    let mut query = vec![0.0_f32; 1536];
    query[0] = 1.0;
    let found = find(&table, Search::vector(query).top(1)).await.unwrap();
    assert_eq!(found_ids(&found), [999]);
    let page = table.list(List::new().top(4).skip(510)).await.unwrap();
    assert_eq!(ids(&page), [510, 511, 512, 513]);
    table.delete(all).await.unwrap();
    assert_eq!(table.list(List::new()).await.unwrap(), NONE);
}

/// No order is also what [`List::new`] has.
#[tokio::test]
async fn test_empty_order_by_preserves_unordered_reads() {
    let (server, table) = made(definition()).await;
    write(&table, &records(0..3)).await.unwrap();
    let page = table.list(List::new().top(1).skip(1)).await.unwrap();
    assert_eq!(ids(&page), [1]);
    for request in server.service.find("POST", "/scroll") {
        assert!(request.body.get("order_by").is_none());
    }
}

#[tokio::test]
async fn test_missing_collection_errors() {
    let server = Server::new();
    let table = open(&server.service, "test", definition()).unwrap();
    let error = table.get([1]).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
    assert_eq!(status(&error), Some(404));
    let error = find(&table, Search::vector([1.0, 0.0, 0.0]))
        .await
        .unwrap_err();
    assert_eq!(status(&error), Some(404));
}
