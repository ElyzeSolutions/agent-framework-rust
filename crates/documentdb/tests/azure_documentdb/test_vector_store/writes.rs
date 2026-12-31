//! Writes and deletes records.

use agent_framework_types::ErrorKind;
use agent_framework_vectors::Key;
use mongodb::bson::doc;
use serde_json::json;

use crate::fixtures::{Fields, collection, keep, opened, record, written};
use crate::support::Trouble;

/// The compiler refuses keys of other types for a read.
#[tokio::test]
async fn test_keys_are_strict_before_io() {
    for (fields, keys) in [
        (
            Fields::default(),
            vec![json!(true), json!(1.5), json!({}), json!("x".repeat(2049))],
        ),
        (
            Fields::numbers(),
            vec![json!(true), json!(1.5), json!(1_u64 << 63), json!(-1e19)],
        ),
    ] {
        let (fake, table) = opened(fields.build().unwrap()).await;
        for key in keys {
            let records = [record(key.clone(), json!({}))];
            let written = table.upsert_with(&records, &keep()).await;
            assert!(written.is_err(), "{key}");
        }
        assert_eq!(fake.seen().len(), 0);
    }
    let (fake, table) = collection().await;
    assert!(table.get(["x".repeat(2049)]).await.is_err());
    assert!(table.get([1]).await.is_err());
    assert_eq!(fake.seen().len(), 0);
}

/// JSON has one kind of whole numbers. A number that is too big, or of another type than the key, stays an error.
#[tokio::test]
async fn test_bson_int64_input_keys_remain_invalid() {
    let (fake, table) = opened(Fields::numbers().build().unwrap()).await;
    let key = json!({ "$numberLong": "1099511627776" });
    let records = [record(key, json!({}))];
    let written = table.upsert_with(&records, &keep()).await;
    assert_eq!(written.unwrap_err().kind(), ErrorKind::InvalidType);
    assert!(table.get(["1099511627776"]).await.is_err());
    assert_eq!(fake.seen().len(), 0);
}

#[tokio::test]
async fn test_record_values_are_type_checked_before_io() {
    let (fake, table) = collection().await;
    for changes in [
        json!({ "number": true }),
        json!({ "number": 1_u64 << 63 }),
        json!({ "ratio": "nan" }),
        json!({ "flag": 1 }),
        json!({ "tags": "tuple" }),
        json!({ "text": ["bytes"] }),
        // Python refuses these names too.
        json!({ "tags": [{ "$where": 1 }] }),
        json!({ "tags": [{ "a.b": 1 }] }),
        json!({ "tags": [{ "": 1 }] }),
    ] {
        let records = [record("one", changes.clone())];
        let written = table.upsert_with(&records, &keep()).await;
        assert!(written.is_err(), "{changes}");
    }
    assert_eq!(fake.seen().len(), 0);
}

/// A number like 2^63 is a normal number for a vector of floats in Rust, so it is not here.
#[tokio::test]
async fn test_vectors_are_validated_before_io() {
    let (fake, table) = collection().await;
    for vector in [
        json!("not-a-vector"),
        json!({ "bytes": 1 }),
        json!([1, true, 0]),
        json!([1, "0", 0]),
        json!([1, null, 0]),
        json!([1, 1e300, 0]),
    ] {
        let records = [record("one", json!({ "embedding": vector }))];
        let written = table.upsert_with(&records, &keep()).await;
        assert!(written.is_err(), "{vector}");
    }
    assert_eq!(fake.seen().len(), 0);
}

#[tokio::test]
async fn test_late_invalid_batch_performs_no_io() {
    let (fake, table) = collection().await;
    let wrong = record("invalid", json!({ "embedding": [1, "invalid", 0] }));
    let records = [record("valid", json!({})), wrong];
    assert!(table.upsert_with(&records, &keep()).await.is_err());
    assert_eq!(fake.seen().len(), 0);
}

#[tokio::test]
async fn test_document_size_preflight_performs_no_io() {
    let (fake, table) = collection().await;
    let text = "x".repeat(16 * 1024 * 1024);
    let records = [record("one", json!({ "text": text }))];
    let error = table.upsert_with(&records, &keep()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.to_string().contains("16 MiB BSON"), "{error}");
    assert_eq!(fake.seen().len(), 0);
}

/// The size of a part is 25 000 records here. In Python the test makes it smaller.
#[tokio::test]
async fn test_upsert_chunks_and_reports_partial_writes() {
    let (fake, table) = collection().await;
    let records = (0..=25_000).map(|id| record(id.to_string(), json!({})));
    let records: Vec<_> = records.collect();
    fake.trouble("update", Trouble::Answer(doc! { "ok": 1, "n": 25_000 }));
    fake.trouble("update", Trouble::Refuse(1, "InternalError"));
    let error = table.upsert_with(&records, &keep()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
    assert!(error.to_string().contains("25000 of 25001"), "{error}");
    let sizes = fake.commands("update");
    let sizes = sizes
        .iter()
        .map(|it| it.get_array("updates").unwrap().len());
    assert_eq!(sizes.collect::<Vec<_>>(), [25_000, 1]);
}

/// The last record of a key wins, so only this one goes to the service.
#[tokio::test]
async fn test_upsert_preserves_order_and_duplicate_keys() {
    let (fake, table) = collection().await;
    let records = [
        record("same", json!({})),
        record("other", json!({})),
        record("same", json!({ "text": "last" })),
    ];
    let keys = table.upsert_with(&records, &keep()).await.unwrap();
    assert_eq!(keys, ["same", "other", "same"].map(Key::from));
    let documents = written(&fake);
    assert_eq!(documents.len(), 2);
    assert_eq!(documents[0].get_str("body").unwrap(), "last");
}

#[tokio::test]
async fn test_empty_key_batches_perform_no_io() {
    let (fake, table) = collection().await;
    let none = Vec::<String>::new();
    assert_eq!(table.get(none.clone()).await.unwrap().len(), 0);
    table.delete(none).await.unwrap();
    assert_eq!(fake.seen().len(), 0);
}

#[tokio::test]
async fn test_delete_preflights_all_keys_before_io() {
    let (fake, table) = collection().await;
    let keys = [Key::from("valid"), Key::from(1)];
    assert!(table.delete(keys).await.is_err());
    let keys = ["valid".to_owned(), "x".repeat(2049)];
    assert!(table.delete(keys).await.is_err());
    assert_eq!(fake.seen().len(), 0);
}

#[tokio::test]
async fn test_delete_reports_partial_batches() {
    let (fake, table) = collection().await;
    fake.trouble("delete", Trouble::Answer(doc! { "ok": 1, "n": 0 }));
    fake.trouble("delete", Trouble::Refuse(1, "InternalError"));
    let keys = (0..=1000).map(|id| id.to_string());
    let error = table.delete(keys).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
    assert!(error.to_string().contains("1000 of 1001"), "{error}");
}
