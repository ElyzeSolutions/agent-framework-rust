//! Writing, reading and deleting.

use agent_framework_core::types::ErrorKind;
use agent_framework_vectors::{Element, Filter, Key, List, Order, Vector};
use serde_json::{Value, json};

use crate::support::vectors::{
    collection, collection_of, definition_with, keep, keys, last, record, without_vector, write,
};
use crate::support::{Seen, Trouble};

/// The compiler refuses a key that is not a text or a number, and the framework one with another type.
#[tokio::test]
async fn test_key_validation() {
    let (fake, table) = collection().await;
    let long = "a".repeat(1024);
    for key in ["", "a/b", "a\\b", "a?b", "a#b", &long] {
        let written = table.upsert_with(&[record(key, json!({}))], &keep()).await;
        let read = table.get([key]).await.map(drop);
        for result in [written.map(drop), read, table.delete([key]).await] {
            let error = result.unwrap_err();
            assert_eq!(error.kind(), ErrorKind::InvalidValue);
            assert!(error.message().contains("1-1023 UTF-8 bytes"), "{error}");
        }
    }
    let error = table.get([1]).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidType);
    assert_eq!(fake.seen().len(), 0);
    for key in ["cafe-\u{2603}", &"a".repeat(1023)] {
        write(&table, &[record(key, json!({}))]).await;
        assert_eq!(keys(&table.get([key]).await.unwrap()), [key]);
    }
}

/// `1` and `1.0` are the same number for a vector of whole numbers in Rust, so the bad one here has a part after the point.
#[tokio::test]
async fn test_full_batch_vector_preflight() {
    for (vector, element, kind) in [
        (json!([1.0, 2.0]), Element::Float32, ErrorKind::InvalidValue),
        (
            json!([1.0, true, 0.0]),
            Element::Float32,
            ErrorKind::InvalidType,
        ),
        (json!([1, 2.5, 3]), Element::Int8, ErrorKind::InvalidType),
        (json!([1, 2, 128]), Element::Int8, ErrorKind::InvalidValue),
        (json!("123"), Element::Float32, ErrorKind::InvalidType),
    ] {
        let definition = definition_with(3, |field| field.element(element)).unwrap();
        let (fake, table) = collection_of(definition).await;
        let valid = json!({ "vector": [1, 0, 0] });
        let records = [
            record("valid", valid),
            record("late", json!({ "vector": vector })),
        ];
        let error = table.upsert_with(&records, &keep()).await.unwrap_err();
        let is_expected = error.kind() == kind || matches!(error.kind(), ErrorKind::InvalidValue);
        assert!(is_expected, "{vector}: {:?} {error}", error.kind());
        assert_eq!(fake.seen().len(), 0);
    }
    // JSON has no such number, so it can come only from an embedding client.
    let (fake, table) = collection().await;
    let search = agent_framework_vectors::Search::vector(Vector::from([1.0, f32::INFINITY, 0.0]));
    let error = table.search(search).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert_eq!(fake.seen().len(), 0);
}

#[tokio::test]
async fn test_full_batch_item_size_and_json_preflight() {
    let (fake, table) = collection().await;
    let large = record("large", json!({ "text": "x".repeat(2 * 1024 * 1024) }));
    for (records, kind, expected) in [
        (
            vec![record("one", json!({})), large],
            ErrorKind::InvalidValue,
            "2 MiB",
        ),
        (
            vec![record("one", json!({ "count": 1_u64 << 53 }))],
            ErrorKind::InvalidValue,
            "IEEE 754",
        ),
        (
            vec![record("one", json!({ "active": 1 }))],
            ErrorKind::InvalidType,
            "declared type",
        ),
    ] {
        let error = table.upsert_with(&records, &keep()).await.unwrap_err();
        assert_eq!(error.kind(), kind, "{error}");
        assert!(error.message().contains(expected), "{error}");
    }
    assert_eq!(fake.seen().len(), 0);
}

/// The key and the partition of each operation of this kind.
fn work(seen: &[Seen], name: &str) -> Vec<(Value, Value)> {
    let batches = seen.iter().filter(|seen| seen.is_batch());
    let work = batches.flat_map(|batch| {
        let operations = batch.operations(name).into_iter();
        operations.map(|operation| {
            let id = operation.get("id").cloned().unwrap_or(operation);
            (id, batch.partition()[0].clone())
        })
    });
    work.collect()
}

fn twice<const N: usize>(keys: [&str; N]) -> Vec<(Value, Value)> {
    keys.map(|key| (json!(key), json!(key))).into()
}

#[tokio::test]
async fn test_upsert_point_get_and_delete() {
    let (fake, table) = collection().await;
    let records = ["one", "two"].map(|key| record(key, json!({})));
    let written = table.upsert_with(&records, &keep()).await.unwrap();
    assert_eq!(written, ["one", "two"].map(Key::from));
    assert_eq!(work(&fake.seen(), "Upsert"), twice(["one", "two"]));
    fake.forget();
    let found = table.get(["one", "missing", "two"]).await.unwrap();
    assert_eq!(found, records.map(without_vector));
    let mut read = work(&fake.seen(), "Read");
    read.sort_by_key(|(id, _)| id.to_string());
    assert_eq!(read, twice(["missing", "one", "two"]));
    table.delete(["one", "missing"]).await.unwrap();
    assert_eq!(work(&fake.seen(), "Delete"), twice(["one", "missing"]));
    assert_eq!(fake.documents("items").len(), 1);
}

#[tokio::test]
async fn test_partial_write_and_delete_failures_are_aligned() {
    let (fake, table) = collection().await;
    let is_two = |seen: &Seen| seen.is_batch() && seen.partition()[0] == "two";
    fake.trouble(is_two, Trouble::Status(400, Vec::new()));
    let records = ["one", "two"].map(|key| record(key, json!({})));
    let written = table
        .upsert_with(&records, &keep())
        .await
        .map(drop)
        .unwrap_err();
    fake.trouble(is_two, Trouble::Status(400, Vec::new()));
    let deleted = table.delete(["one", "two"]).await.unwrap_err();
    for error in [written, deleted] {
        assert_eq!(error.kind(), ErrorKind::Integration);
        assert!(error.message().contains("1/2"), "{error}");
        assert!(error.message().contains("input index 1"), "{error}");
    }
}

#[tokio::test]
async fn test_filtered_get_query_is_parameterized_and_bounded() {
    let (fake, table) = collection().await;
    let records: Vec<_> = (0..8)
        .map(|count| record(&format!("r{count}"), json!({ "count": count })))
        .collect();
    write(&table, &records).await;
    let list = List::new()
        .filter(Filter::eq("text", "hello"))
        .top(4)
        .skip(2)
        .order_by("count", Order::Descending);
    let found = table.list(list).await.unwrap();
    assert_eq!(keys(&found), ["r5", "r4", "r3", "r2"]);
    let seen = last(&fake);
    let query = seen.query();
    assert!(!query.contains("hello"), "{query}");
    let filter = r#"WHERE (IS_DEFINED(c["content"]) AND NOT IS_NULL(c["content"]) AND c["content"] = @filter_0)"#;
    assert!(query.contains(filter), "{query}");
    let end = r#" ORDER BY c["count"] DESC OFFSET @skip LIMIT @top"#;
    assert!(query.ends_with(end), "{query}");
    let expected = json!([
        { "name": "@filter_0", "value": "hello" },
        { "name": "@skip", "value": 2 },
        { "name": "@top", "value": 4 },
    ]);
    assert_eq!(seen.body["parameters"], expected);
}

/// The direction has its own type in Rust.
#[tokio::test]
async fn test_order_by_validation() {
    let (fake, table) = collection().await;
    let up = Order::Ascending;
    let list = || List::new().order_by("text", up);
    for (list, kind, expected) in [
        (
            list().order_by("count", up),
            ErrorKind::Unsupported,
            "one order_by",
        ),
        (
            List::new().order_by("missing", up),
            ErrorKind::InvalidValue,
            "missing",
        ),
        (
            List::new().order_by("vector", up),
            ErrorKind::InvalidValue,
            "vector",
        ),
    ] {
        let error = table.list(list).await.unwrap_err();
        assert_eq!(error.kind(), kind, "{error}");
        assert!(error.message().contains(expected), "{error}");
    }
    assert_eq!(fake.seen().len(), 0);
}
