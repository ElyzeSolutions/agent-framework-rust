//! Tests of Python with a live server: records and searches.

use std::collections::HashMap;

use agent_framework_redis::Storage;
use agent_framework_redis::redis::cmd;
use agent_framework_types::{ErrorKind, JsonMap};
use agent_framework_vectors::store::VectorStore;
use agent_framework_vectors::{
    Filter, GetOptions, IndexKind, List, Metric, Order, Search, SearchResult,
};
use serde_json::{Value, json};

use crate::records::{
    Live, STORAGES, Table, definition, definition_with, ids, keep, record, sized,
};

async fn list(table: &Table, filter: Filter) -> Vec<JsonMap> {
    table.list(List::new().filter(filter)).await.unwrap()
}

async fn found(table: &Table, filter: Filter) -> Vec<String> {
    let records = list(table, filter).await;
    ids(&records).into_iter().map(str::to_owned).collect()
}

async fn search(table: &Table, search: Search) -> Vec<SearchResult<JsonMap>> {
    table.search(search).await.unwrap().collect().await.unwrap()
}

fn near() -> Search {
    Search::vector([1.0, 0.0])
}

fn vectors() -> GetOptions {
    GetOptions::new().include_vectors()
}

#[tokio::test]
async fn test_live_native_filters_and_literal_escaping() {
    let texts = [
        "",
        "Case",
        "case",
        "a,b|c{}[]()@:$!\\*?~-'\"+=<>/%#",
        "inside space",
        "é漢字",
    ];
    for storage in STORAGES {
        let live = Live::new(storage).await;
        let table = live.made("filters", definition()).await;
        let records = texts.iter().enumerate().map(|(number, text)| {
            let values = json!({ "text": text, "number": number, "enabled": number % 2 == 0 });
            record(&number.to_string(), values)
        });
        let records: Vec<_> = records.collect();
        table.upsert_with(&records, &keep()).await.unwrap();
        for (number, text) in texts.iter().enumerate() {
            let ids = found(&table, Filter::eq("text", *text)).await;
            assert_eq!(ids, [number.to_string()], "{text}");
        }
        let nothing = Vec::<JsonMap>::new();
        assert_eq!(list(&table, Filter::eq("number", true)).await, nothing);
        assert_eq!(list(&table, Filter::eq("enabled", 1)).await, nothing);
        assert_eq!(list(&table, Filter::eq("enabled", true)).await.len(), 3);
        let some = json!([null, 1, 3]);
        let ends = Filter::lt("number", 1).or(Filter::gt("number", 3));
        for (filter, expected) in [
            (Filter::between("number", 1, 3), vec!["1", "2", "3"]),
            (Filter::is_in("number", some), vec!["1", "3"]),
            (Filter::not_in("number", [1, 3]), vec!["0", "2", "4", "5"]),
            (ends.and(!Filter::eq("enabled", false)), vec!["0", "4"]),
        ] {
            assert_eq!(found(&table, filter).await, expected);
        }
        let both = Filter::contains_all("tags", ["red", "blue"]);
        assert_eq!(list(&table, both).await.len(), texts.len());
        let none = Filter::contains_any("tags", Vec::<Value>::new());
        assert_eq!(list(&table, none).await, nothing);
        let exists = Filter::exists("text");
        assert_eq!(list(&table, exists.clone()).await.len(), texts.len());
        if storage == Storage::Json {
            let nulls = json!({ "text": null, "number": null, "enabled": null });
            let upsert = [record("null", nulls)];
            table.upsert_with(&upsert, &keep()).await.unwrap();
            assert_eq!(found(&table, Filter::is_null("number")).await, ["null"]);
            assert_eq!(found(&table, Filter::is_null("enabled")).await, ["null"]);
            let numbers = list(&table, Filter::is_not_null("number")).await;
            assert_eq!(numbers.len(), texts.len());
            assert_eq!(list(&table, exists).await.len(), texts.len() + 1);
            let others = found(&table, Filter::ne("text", "Case")).await;
            assert!(others.contains(&"null".to_owned()), "{others:?}");
        }
        live.clean().await;
    }
}

#[tokio::test]
async fn test_live_missing_fields_are_not_null() {
    for storage in STORAGES {
        let live = Live::new(storage).await;
        let table = live.made("missing", definition()).await;
        let records = ["complete", "missing"].map(|key| record(key, json!({})));
        table.upsert_with(&records, &keep()).await.unwrap();
        let place = format!("{}missing", live.store.key_prefix("missing").unwrap());
        let remove = match storage {
            Storage::Json => cmd("JSON.DEL").arg(place).arg("$.number").clone(),
            Storage::Hash => cmd("HDEL").arg(place).arg("number").clone(),
        };
        let removed: i64 = live.raw(&remove).await;
        assert_eq!(removed, 1);
        for (filter, expected) in [
            (Filter::exists("number"), vec!["complete"]),
            (Filter::ne("number", 999), vec!["complete"]),
            (Filter::is_null("number"), vec![]),
        ] {
            assert_eq!(found(&table, filter).await, expected);
        }
        let error = table.get(["missing"]).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
        assert!(error.message().contains("missing"), "{error}");
        live.clean().await;
    }
}

fn assert_scores(found: &[SearchResult<JsonMap>], expected: &[f64]) {
    let scores: Vec<_> = found.iter().map(|found| found.score.unwrap()).collect();
    assert_eq!(scores.len(), expected.len(), "{scores:?}");
    for (score, expected) in scores.iter().zip(expected) {
        assert!((score - expected).abs() < 1e-6, "{scores:?}");
    }
}

#[tokio::test]
async fn test_live_scores_thresholds_and_paging() {
    let cosine = [0.0, 0.292_893_218, 1.0];
    for (metric, expected) in [
        (Metric::Default, cosine),
        (Metric::CosineDistance, cosine),
        (Metric::EuclideanSquaredDistance, [0.0, 1.0, 2.0]),
        (Metric::Other("redis.ip".to_owned()), [0.0, 0.0, 1.0]),
    ] {
        for storage in STORAGES {
            let live = Live::new(storage).await;
            let shape = definition_with(2, metric.clone(), IndexKind::Flat);
            let table = live.made("scores", shape).await;
            let records = [
                record("one", json!({ "vector": [1.0, 0.0], "number": 0 })),
                record("two", json!({ "vector": [1.0, 1.0], "number": 1 })),
                record("three", json!({ "vector": [0.0, 1.0], "number": 2 })),
            ];
            table.upsert_with(&records, &keep()).await.unwrap();
            assert_scores(&search(&table, near().top(10)).await, &expected);
            let page = search(&table, near().top(1).skip(1)).await;
            assert_scores(&page, &expected[1..2]);
            let bounded = || near().score_threshold(expected[1] + 1e-6).top(5);
            let page = search(&table, bounded().skip(1).include_vectors()).await;
            assert_eq!(page.len(), 1);
            assert!(page[0].record.contains_key("vector"));
            assert_eq!(search(&table, bounded().skip(2)).await.len(), 0);
            let filter = Filter::gt("number", 0);
            assert_eq!(search(&table, bounded().filter(filter)).await.len(), 1);
            let same = search(&table, near().score_threshold(0.0)).await;
            assert_ne!(same.len(), 0);
            let other = Search::vector([0.0, 1.0]).vector_field("other_vector");
            assert_scores(&search(&table, other).await, &[0.0; 3]);
            let list = List::new().order_by("number", Order::Descending);
            let page = table.list(list.skip(1).top(1)).await.unwrap();
            assert_eq!(ids(&page), ["two"]);
            live.clean().await;
        }
    }
}

#[tokio::test]
async fn test_live_unicode_keys_and_text_roundtrip() {
    for storage in STORAGES {
        let live = Live::new(storage).await;
        let name = "unicode:é";
        let table = live.made(name, definition()).await;
        let source = [
            record("abc", json!({ "text": "Plain text" })),
            record("aébéc", json!({ "text": "Café 漢字" })),
        ];
        let keys = table.upsert_with(&source, &keep()).await.unwrap();
        assert_eq!(keys, ["abc", "aébéc"].map(Into::into));
        let read = table.get_with(["abc", "aébéc"], &vectors()).await;
        assert_eq!(read.unwrap(), source);
        assert_eq!(
            found(&table, Filter::eq("text", "Café 漢字")).await,
            ["aébéc"]
        );
        let options = JsonMap::new();
        assert_eq!(live.store.list_collections(&options).await.unwrap(), [name]);
        table.delete(["abc"]).await.unwrap();
        let read = table.get_with(["aébéc"], &vectors()).await.unwrap();
        assert_eq!(read, source[1..]);
        live.store.delete_collection(name, &options).await.unwrap();
        assert!(!live.store.collection_exists(name, &options).await.unwrap());
    }
}

#[tokio::test]
async fn test_live_hnsw_and_native_tag_boundary() {
    for storage in STORAGES {
        let live = Live::new(storage).await;
        let shape = definition_with(2, Metric::Default, IndexKind::Hnsw);
        let table = live.made("hnsw", shape).await;
        let text = "x".repeat(4096);
        let source = record("one", json!({ "text": text }));
        table.upsert_with(&[source], &keep()).await.unwrap();
        assert_eq!(found(&table, Filter::eq("text", text)).await, ["one"]);
        assert_eq!(search(&table, near()).await.len(), 1);
        assert_eq!(search(&table, near().score_threshold(0.0)).await.len(), 1);
        live.clean().await;
    }
}

#[tokio::test]
async fn test_live_native_json_null_vectors_and_empty_arrays() {
    for storage in STORAGES {
        let live = Live::new(storage).await;
        let table = live.made("null-vectors", definition()).await;
        if storage == Storage::Hash {
            let source = record("one", json!({ "vector": null }));
            let error = table.upsert_with(&[source], &keep()).await.unwrap_err();
            assert_eq!(error.kind(), ErrorKind::Unsupported);
            assert!(error.message().contains("no native null"), "{error}");
            assert_eq!(table.list(List::new()).await.unwrap().len(), 0);
        } else {
            let source = record("one", json!({ "vector": null, "tags": [] }));
            table.upsert_with(&[source], &keep()).await.unwrap();
            let read = table.get_with(["one"], &vectors()).await.unwrap();
            assert_eq!(read[0]["vector"], Value::Null);
            assert_eq!(list(&table, Filter::exists("tags")).await.len(), 1);
            let red = Filter::contains("tags", "red");
            assert_eq!(list(&table, red).await.len(), 0);
            assert_eq!(search(&table, near()).await.len(), 0);
            let source = record("one", json!({ "tags": [""] }));
            table.upsert_with(&[source], &keep()).await.unwrap();
            let empty = Filter::contains("tags", "");
            assert_eq!(list(&table, empty).await.len(), 1);
        }
        live.clean().await;
    }
}

/// `JSON.SET` fails for a key with something else in it. A hash has no such case, because the store deletes the old value first.
#[tokio::test]
async fn test_live_json_partial_batch_failure_is_explicit() {
    let live = Live::new(Storage::Json).await;
    let table = live.made("partial", definition()).await;
    let bad = format!("{}bad", live.store.key_prefix("partial").unwrap());
    let _: String = live.raw(cmd("SET").arg(&bad).arg("wrong type")).await;
    let records = ["good", "bad"].map(|key| record(key, json!({})));
    let error = table.upsert_with(&records, &keep()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
    assert_eq!(table.get(["good"]).await.unwrap().len(), 1);
    let kept: String = live.raw(cmd("GET").arg(&bad)).await;
    assert_eq!(kept, "wrong type");
    live.forget(&bad).await;
    live.clean().await;
}

#[tokio::test]
async fn test_live_1000_records_multiple_1536_vectors() {
    let vector = vec![0.01; 1536];
    let records = (0..1000).map(|number| {
        let values = json!({ "number": number, "vector": vector, "other_vector": vector });
        record(&number.to_string(), values)
    });
    let records: Vec<_> = records.collect();
    for storage in STORAGES {
        let live = Live::new(storage).await;
        let table = live.made("large", sized(1536)).await;
        let keys = table.upsert_with(&records, &keep()).await.unwrap();
        assert_eq!(keys.len(), 1000);
        let all = table.list(List::new().top(1000)).await.unwrap();
        assert_eq!(all.len(), 1000);
        let read = table.get_with(["999"], &vectors()).await.unwrap();
        assert_eq!(read[0]["other_vector"].as_array().unwrap().len(), 1536);
        let page = Search::vector(vec![0.01_f32; 1536]).top(5).skip(10);
        assert_eq!(search(&table, page).await.len(), 5);
        let last = List::new().filter(Filter::gte("number", 990)).top(20);
        assert_eq!(table.list(last).await.unwrap().len(), 10);
        table.delete(keys).await.unwrap();
        assert_eq!(table.list(List::new().top(1)).await.unwrap().len(), 0);
        live.clean().await;
    }
}

#[tokio::test]
async fn test_live_crud_native_storage_and_isolation() {
    for storage in STORAGES {
        let live = Live::new(storage).await;
        let table = live.open("one", definition());
        assert!(!table.exists().await.unwrap());
        table.ensure_exists().await.unwrap();
        table.ensure_exists().await.unwrap();
        let neighbor = live.made("one:two", definition()).await;
        let records = ["same", "two"].map(|key| record(key, json!({})));
        let keys = table.upsert_with(&records, &keep()).await.unwrap();
        assert_eq!(keys, ["same", "two"].map(Into::into));
        let other = record("same", json!({ "text": "Neighbor" }));
        neighbor.upsert_with(&[other], &keep()).await.unwrap();
        let read = table.get(["two", "missing", "same"]).await.unwrap();
        assert_eq!(ids(&read), ["two", "same"]);
        assert!(!read[0].contains_key("vector"));
        let read = table.get_with(["same"], &vectors()).await.unwrap();
        assert_eq!(read, records[..1]);
        assert_eq!(neighbor.get(["same"]).await.unwrap()[0]["text"], "Neighbor");

        let place = format!("{}same", live.store.key_prefix("one").unwrap());
        if storage == Storage::Hash {
            let hash: HashMap<String, Vec<u8>> = live.raw(cmd("HGETALL").arg(place)).await;
            assert_eq!(hash["content"], b"Hello, world*");
            assert_eq!(hash["enabled"], b"true");
            let fields = table.definition().fields().iter();
            assert!(
                fields
                    .clone()
                    .all(|field| hash.contains_key(field.storage_name()))
            );
            assert_eq!(hash.len(), fields.count());
        } else {
            let document: String = live.raw(cmd("JSON.GET").arg(place)).await;
            let document: Value = serde_json::from_str(&document).unwrap();
            assert_eq!(document["embedding"], json!([1.0, 0.0]));
            assert_eq!(document["enabled"], true);
        }

        let replaced = record("same", json!({ "text": "Replaced" }));
        table.upsert_with(&[replaced], &keep()).await.unwrap();
        let old = List::new().filter(Filter::eq("text", "Hello, world*"));
        let page = table.list(old.top(1).skip(1)).await.unwrap();
        assert_eq!(page.len(), 0);
        table.delete(["two", "missing"]).await.unwrap();
        assert_eq!(table.get(["two"]).await.unwrap().len(), 0);
        table.ensure_deleted().await.unwrap();
        assert!(neighbor.exists().await.unwrap());
        assert_eq!(neighbor.get(["same"]).await.unwrap().len(), 1);
        live.clean().await;
    }
}
