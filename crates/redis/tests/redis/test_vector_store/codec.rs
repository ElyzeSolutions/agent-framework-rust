//! Records in the form of the server.

use std::collections::BTreeSet;

use agent_framework_core::embedding::EmbeddingOptions;
use agent_framework_redis::Storage;
use agent_framework_types::{Content, ErrorKind, JsonMap};
use agent_framework_vectors::{Definition, Field, FieldType, Generate, GetOptions, Key};
use serde_json::{Value, json};

use crate::records::{
    Embedder, STORAGES, Table, keep, map, one, place, plain, ready, record, sized, store,
};
use crate::support::Fake;
use crate::support::data::Entry;

/// The value of one field in the server.
fn stored(fake: &Fake, key: &str, field: &str) -> Vec<u8> {
    match fake.entry(&place(key)) {
        Some(Entry::Hash(hash)) => hash[field].clone(),
        Some(Entry::Json(value)) => value[field].to_string().into_bytes(),
        other => panic!("{other:?}"),
    }
}

fn bytes_32(numbers: &[f32]) -> Vec<u8> {
    numbers.iter().copied().flat_map(f32::to_le_bytes).collect()
}

fn bytes_64(numbers: &[f64]) -> Vec<u8> {
    numbers.iter().copied().flat_map(f64::to_le_bytes).collect()
}

fn vectors() -> GetOptions {
    GetOptions::new().include_vectors()
}

/// The store refuses the batch, and the server sees nothing of it.
async fn refused(storage: Storage, records: &[JsonMap]) -> agent_framework_types::Error {
    let (fake, table) = ready(storage).await;
    let error = table.upsert_with(records, &keep()).await.unwrap_err();
    assert_eq!(fake.texts(""), Vec::<String>::new(), "{records:?}");
    error
}

#[tokio::test]
async fn test_native_codecs_and_multiple_vectors() {
    for storage in STORAGES {
        let (fake, table) = ready(storage).await;
        let source = one();
        table.upsert_with(&[one()], &keep()).await.unwrap();
        let names: BTreeSet<_> = match fake.entry(&place("one")).unwrap() {
            Entry::Hash(hash) => hash.into_keys().collect(),
            Entry::Json(value) => value.as_object().unwrap().keys().cloned().collect(),
            other => panic!("{other:?}"),
        };
        let fields = table.definition().fields().iter();
        let expected: BTreeSet<_> = fields
            .map(|field| field.storage_name().to_owned())
            .collect();
        assert_eq!(names, expected);
        let get = |field: &str| stored(&fake, "one", field);
        assert_eq!(get("number"), b"1.5");
        assert_eq!(get("enabled"), b"true");
        let payload: Value = serde_json::from_slice(&get("payload")).unwrap();
        assert_eq!(payload, source["payload"]);
        if storage == Storage::Hash {
            assert_eq!(get("content"), b"Hello, world*");
            assert_eq!(get("embedding"), bytes_32(&[1.0, 0.0]));
            assert_eq!(get("other_vector"), bytes_64(&[0.0, 1.0]));
        } else {
            assert_eq!(get("content"), b"\"Hello, world*\"");
            assert_eq!(get("embedding"), b"[1.0,0.0]");
            assert_eq!(get("other_vector"), b"[0.0,1.0]");
        }
        let read = table.get_with(["one"], &vectors()).await.unwrap();
        assert_eq!(read, [source]);
        assert_eq!(table.get(["one"]).await.unwrap(), [plain(one())]);
    }
}

#[tokio::test]
async fn test_invalid_vectors_reject_entire_batch() {
    // JSON has no number for infinite, so the type of Rust brings it.
    for vector in [
        json!([true, 0.0]),
        json!(["1", "0"]),
        json!([1e100, 0]),
        json!([0.0, 0.0]),
        json!([1.0]),
        json!([[1.0, 0.0]]),
    ] {
        for storage in STORAGES {
            let bad = record("two", json!({ "vector": vector }));
            let error = refused(storage, &[one(), bad]).await;
            let kind = error.kind();
            assert!(
                matches!(kind, ErrorKind::InvalidValue | ErrorKind::InvalidType),
                "{vector}: {error}"
            );
        }
    }
    for number in [f32::NAN, f32::INFINITY] {
        for storage in STORAGES {
            let (fake, table) = ready(storage).await;
            let table = table.with_embedder(Embedder::new([number, 0.0]));
            let source = record("two", json!({ "vector": "source" }));
            let options = keep().generate(Generate::Only(vec!["vector".to_owned()]));
            table.upsert_with(&[source], &options).await.unwrap_err();
            assert_eq!(fake.texts(""), Vec::<String>::new());
        }
    }
}

#[tokio::test]
async fn test_selected_embedding_generation() {
    for storage in STORAGES {
        let (_fake, table) = ready(storage).await;
        let embedder = Embedder::new([0.5, 0.5]);
        let table = table.with_embedder(embedder.clone());
        let options = keep().generate(Generate::Only(vec!["vector".to_owned()]));
        let source = record("one", json!({ "vector": "source" }));
        table.upsert_with(&[source], &options).await.unwrap();
        let read = table.get_with(["one"], &vectors()).await.unwrap();
        assert_eq!(read[0]["vector"], json!([0.5, 0.5]));
        assert_eq!(read[0]["other_vector"], json!([0.0, 1.0]));
        let size = EmbeddingOptions::new().dimensions(2);
        assert_eq!(embedder.calls(), [(vec![Content::text("source")], size)]);

        let texts = json!({ "vector": "source", "other_vector": "source" });
        table.upsert(&[record("one", texts)]).await.unwrap();
        assert_eq!(embedder.calls().len(), 2);
        table.upsert_with(&[one()], &keep()).await.unwrap();
        assert_eq!(embedder.calls(), []);
    }
}

#[tokio::test]
async fn test_lossy_tag_values_rejected() {
    let long = "a".repeat(4097);
    for text in [" leading", "trailing ", "\0", "a\u{1f}b", &long] {
        for storage in STORAGES {
            let error = refused(storage, &[record("one", json!({ "text": text }))]).await;
            assert_eq!(error.kind(), ErrorKind::InvalidValue, "{text:?}");
        }
    }
}

#[tokio::test]
async fn test_indexed_field_types_reject_lossy_values() {
    for (field, value) in [
        ("number", json!(true)),
        ("number", json!((1_i64 << 53) + 1)),
        ("enabled", json!(1)),
        ("tags", json!(["ok", 1])),
    ] {
        for storage in STORAGES {
            let mut bad = one();
            bad.insert(field.to_owned(), value.clone());
            let error = refused(storage, &[bad]).await;
            let kind = error.kind();
            assert!(
                matches!(kind, ErrorKind::InvalidValue | ErrorKind::InvalidType),
                "{field} {value}: {error}"
            );
        }
    }
}

#[tokio::test]
async fn test_json_null_and_hash_rejection() {
    let error = refused(Storage::Hash, &[record("one", json!({ "text": null }))]).await;
    assert_eq!(error.kind(), ErrorKind::Unsupported);
    assert!(error.message().contains("no native null"), "{error}");

    let (_fake, table) = ready(Storage::Json).await;
    let nulls = json!({ "text": null, "number": null, "enabled": null, "vector": null });
    let source = record("one", nulls);
    let options = keep();
    let upsert = table.upsert_with(std::slice::from_ref(&source), &options);
    upsert.await.unwrap();
    let read = table.get_with(["one"], &vectors()).await.unwrap();
    assert_eq!(read, [source]);

    for storage in STORAGES {
        let bad = place("bad");
        let error = refused(storage, &[map(json!({ "id": "missing" }))]).await;
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(error.message().contains("missing"), "{error}");

        let (fake, table) = ready(storage).await;
        match storage {
            Storage::Json => fake.run(&["JSON.SET", &bad, "$", r#"{"record_id":"bad"}"#]),
            Storage::Hash => fake.run(&["HSET", &bad, "record_id", "bad"]),
        };
        let error = table.get(["bad"]).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
        assert!(error.message().contains("missing"), "{error}");
    }
}

#[tokio::test]
async fn test_unindexed_data_is_not_subject_to_tag_restrictions() {
    let payload = json!({ "text": " whitespace\u{1f}", "large": "x".repeat(8000) });
    for storage in STORAGES {
        let (_fake, table) = ready(storage).await;
        let source = record("one", json!({ "payload": payload }));
        table.upsert_with(&[source], &keep()).await.unwrap();
        let read = table.get(["one"]).await.unwrap();
        assert_eq!(read[0]["payload"], payload);
    }
}

#[tokio::test]
async fn test_missing_required_fields_are_not_silently_omitted() {
    for storage in STORAGES {
        let (fake, table) = ready(storage).await;
        let bad = place("bad");
        match storage {
            Storage::Json => fake.run(&["JSON.SET", &bad, "$", "{}"]),
            Storage::Hash => fake.run(&["HSET", &bad, "unknown", "1"]),
        };
        let error = table.get(["bad"]).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
        assert!(error.message().contains("missing"), "{error}");
    }
}

#[tokio::test]
async fn test_large_batch_codec_without_embedding_calls() {
    let vector = vec![0.01; 1536];
    let records: Vec<_> = (0..1000)
        .map(|number| {
            let vectors = json!({ "vector": vector, "other_vector": vector });
            record(&number.to_string(), vectors)
        })
        .collect();
    for storage in STORAGES {
        let fake = Fake::new().await;
        let embedder = Embedder::new([1.0, 0.0]);
        let table = Table::open(&store(&fake, storage), "unit", sized(1536)).unwrap();
        let table = table.with_embedder(embedder.clone());
        table.ensure_exists().await.unwrap();
        let keys = table.upsert_with(&records, &keep()).await.unwrap();
        assert_eq!(keys.len(), 1000);
        let read = table.get_with(["999"], &vectors()).await.unwrap();
        assert_eq!(read[0]["other_vector"].as_array().unwrap().len(), 1536);
        if storage == Storage::Hash {
            assert_eq!(stored(&fake, "0", "embedding").len(), 1536 * 4);
        }
        assert_eq!(embedder.calls(), []);
    }
}

/// A record of a program is a Rust type with serde.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
struct VectorRecord {
    id: String,
    text: String,
    vector: Option<Vec<f32>>,
}

#[tokio::test]
async fn test_decorated_model_roundtrip_and_generated_keys() {
    use agent_framework_vectors::Collection;

    for storage in STORAGES {
        let fake = Fake::new().await;
        let store = store(&fake, storage);
        let fields = [
            Field::key("id", FieldType::Text),
            Field::data("text", FieldType::Text).indexed(),
            Field::vector("vector", 2),
        ];
        let definition = Definition::new(fields).unwrap();
        let table = Collection::<VectorRecord>::open(&store, "models", definition).unwrap();
        table.ensure_exists().await.unwrap();
        let mut source = VectorRecord {
            id: "one".to_owned(),
            text: "Text".to_owned(),
            vector: Some(vec![1.0, 0.0]),
        };
        let options = keep();
        let upsert = table.upsert_with(std::slice::from_ref(&source), &options);
        upsert.await.unwrap();
        let read = table.get_with(["one"], &vectors()).await.unwrap();
        assert_eq!(read, std::slice::from_ref(&source));
        source.vector = None;
        assert_eq!(table.get(["one"]).await.unwrap(), [source]);

        let key = Field::key("id", FieldType::Text).auto_generated();
        let table = Table::open(&store, "generated", Definition::new([key]).unwrap()).unwrap();
        table.ensure_exists().await.unwrap();
        let empty = [JsonMap::new(), JsonMap::new()];
        let keys = table.upsert_with(&empty, &options).await.unwrap();
        assert_ne!(keys[0], keys[1]);
        let read = table.get(keys.clone()).await.unwrap();
        let read = read
            .iter()
            .map(|record| Key::from(record["id"].as_str().unwrap()));
        assert_eq!(read.collect::<Vec<_>>(), keys);
    }
}
