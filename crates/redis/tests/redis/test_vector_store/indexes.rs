//! Indexes and their names.

use agent_framework_redis::redis::{Client, IntoConnectionInfo, ProtocolVersion};
use agent_framework_redis::{RedisConnection, RedisStore, Storage};
use agent_framework_types::{ErrorKind, JsonMap};
use agent_framework_vectors::store::VectorStore;
use agent_framework_vectors::{Definition, Field, FieldType, IndexKind, List, Metric};
use serde_json::json;

use crate::records::{
    Embedder, STORAGES, Table, definition, keep, one, place, ready, record, store,
};
use crate::support::server::Trouble;
use crate::support::{Fake, wire::show};

const INDEX: &str = "af:vector:64656661756c74:index:756e6974";

/// Names of indexes that this crate never writes.
pub fn foreign_names() -> Vec<Vec<u8>> {
    let names: [&[u8]; 10] = [
        b"", b"not-hex", b"6", b"6F6E65", b"6f 6e65", b"6f6e65 ", b"  ", b"ff", b"\xff", b"eda080",
    ];
    let names = names.iter().map(|name| name.to_vec());
    names.chain([b"20".repeat(257)]).collect()
}

/// The command for the index says the same as the schema of Python.
#[tokio::test]
async fn test_native_schema_and_names() {
    for storage in STORAGES {
        let fake = Fake::new().await;
        let store = store(&fake, storage);
        let table = Table::open(&store, "unit", definition()).unwrap();
        table.ensure_exists().await.unwrap();
        let (on, path, by) = match storage {
            Storage::Json => ("JSON", "$.", " AS "),
            Storage::Hash => ("HASH", "", ""),
        };
        let name = |field: &str| match by {
            "" => String::new(),
            by => format!("{by}{field}"),
        };
        let tag = |field: &str, end: &str| {
            format!(
                "{path}{field}{} TAG SEPARATOR \u{1f} CASESENSITIVE INDEXMISSING INDEXEMPTY{end}",
                name(field)
            )
        };
        let vector = |field: &str, element: &str, metric: &str| {
            format!(
                "{path}{field}{} VECTOR FLAT 6 TYPE {element} DIM 2 DISTANCE_METRIC {metric}",
                name(field)
            )
        };
        let expected = [
            format!("FT.CREATE {INDEX} ON {on} PREFIX 1 {} SCHEMA", place("")),
            tag("content", " SORTABLE"),
            vector("embedding", "FLOAT32", "COSINE"),
            tag("enabled", " SORTABLE"),
            format!(
                "{path}number{} NUMERIC INDEXMISSING SORTABLE",
                name("number")
            ),
            vector("other_vector", "FLOAT64", "L2"),
            tag("record_id", " SORTABLE"),
            tag("tags", ""),
        ];
        assert_eq!(fake.texts("FT.CREATE"), [expected.join(" ")]);

        let key = "key:with:separators";
        table
            .upsert_with(&[record(key, json!({}))], &keep())
            .await
            .unwrap();
        assert_eq!(fake.keys(), [place(key)]);
        assert_eq!(store.key_prefix("unit").unwrap(), place(""));
        assert_eq!(store.index_name("unit").unwrap(), INDEX);
    }
}

#[tokio::test]
async fn test_incompatible_borrowed_clients() {
    let info = "redis://localhost".into_connection_info().unwrap();
    let redis = info.redis_settings().clone();
    let info = info.set_redis_settings(redis.set_protocol(ProtocolVersion::RESP3));
    let client = Client::open(info).unwrap();
    let error = RedisStore::new(RedisConnection::with_client(&client)).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("RESP"), "{error}");
}

#[tokio::test]
async fn test_invalid_schema_fails_without_connecting() {
    let text = || FieldType::Text;
    let map = FieldType::Other("dict".to_owned());
    for storage in STORAGES {
        for field in [
            Field::data("bad", text()).stored_as("field.with.path"),
            Field::data("bad", text()).full_text_indexed(),
            Field::data("bad", FieldType::Json).indexed(),
            Field::data("bad", map.clone()).indexed(),
            Field::data("bad", text()).provider_option("unhandled", true),
            Field::vector("bad", 2).metric(Metric::CosineSimilarity),
            Field::vector("bad", 2).index(IndexKind::IvfFlat),
        ] {
            let fake = Fake::new().await;
            let definition = Definition::new([Field::key("id", text()), field.clone()]).unwrap();
            let error = Table::open(&store(&fake, storage), "bad", definition);
            let error = error.err().unwrap();
            let kind = error.kind();
            assert!(
                matches!(kind, ErrorKind::InvalidValue | ErrorKind::Unsupported),
                "{field:?}: {error}"
            );
            assert_eq!(fake.connections(), 0);
        }
    }
}

/// A clone of the store with another form is the way of Rust for one collection with its own form.
#[tokio::test]
async fn test_collection_overrides_only_default_when_none() {
    for storage in STORAGES {
        let other = if storage == Storage::Hash {
            Storage::Json
        } else {
            Storage::Hash
        };
        let fake = Fake::new().await;
        let store = store(&fake, storage);
        let (first, second) = (Embedder::new([1.0, 0.0]), Embedder::new([0.0, 1.0]));
        for (name, store, storage, embedder) in [
            ("inherited", store.clone(), storage, &first),
            ("overridden", store.storage(other), other, &second),
        ] {
            let table = Table::open(&store, name, definition()).unwrap();
            table
                .with_embedder(embedder.clone())
                .ensure_exists()
                .await
                .unwrap();
            let create = fake.texts("FT.CREATE").pop().unwrap();
            let form = if storage == Storage::Json {
                " ON JSON "
            } else {
                " ON HASH "
            };
            assert!(create.contains(form), "{create}");
        }
        assert_eq!(first.calls(), []);
        assert_eq!(second.calls(), []);
    }
}

#[tokio::test]
async fn test_index_initialization_schema_validation_and_cleanup() {
    for storage in STORAGES {
        let fake = Fake::new().await;
        let table = Table::open(&store(&fake, storage), "unit", definition()).unwrap();
        assert!(!table.exists().await.unwrap());
        table.ensure_exists().await.unwrap();
        let create = fake.texts("FT.CREATE").pop().unwrap();
        // The server reads no option of a field after this one.
        assert!(!create.contains("SORTABLE INDEXMISSING"), "{create}");
        assert!(table.exists().await.unwrap());
        table.ensure_deleted().await.unwrap();
        assert_eq!(
            fake.texts("FT.DROPINDEX"),
            [format!("FT.DROPINDEX {INDEX} DD")]
        );
        let error = table.list(List::new()).await;
        let error = error.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Integration);
        assert!(error.message().contains("does not exist"), "{error}");
    }
}

#[tokio::test]
async fn test_index_validation_is_not_cached() {
    for storage in STORAGES {
        for is_replaced in [false, true] {
            let (fake, table) = ready(storage).await;
            assert_eq!(table.get(["one"]).await.unwrap(), Vec::<JsonMap>::new());
            fake.run(&["FT.DROPINDEX", INDEX]);
            if is_replaced {
                let prefix = place("");
                fake.run(&[
                    "FT.CREATE",
                    INDEX,
                    "ON",
                    "HASH",
                    "PREFIX",
                    "1",
                    &prefix,
                    "SCHEMA",
                ]);
            }
            let error = table.get(["one"]).await.unwrap_err();
            let (kind, text) = if is_replaced {
                (ErrorKind::InvalidValue, "incompatible")
            } else {
                (ErrorKind::Integration, "does not exist")
            };
            assert_eq!(error.kind(), kind);
            assert!(error.message().contains(text), "{error}");
            assert_eq!(fake.commands("FT.INFO").len(), 2);
        }
    }
}

#[tokio::test]
async fn test_missing_server_capability_fails_at_initialization() {
    for storage in STORAGES {
        let fake = Fake::new().await;
        fake.change(|data| data.unknown.extend(["JSON.TYPE", "FT.INFO", "FT._LIST"]));
        let table = Table::open(&store(&fake, storage), "unit", definition()).unwrap();
        let error = table.ensure_exists().await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Integration);
        assert!(error.message().contains("INDEXMISSING"), "{error}");
    }
}

#[tokio::test]
async fn test_store_lists_and_deletes_only_its_namespace() {
    let fake = Fake::new().await;
    let store = store(&fake, Storage::Hash).namespace("scope").unwrap();
    let table = Table::open(&store, "one", definition()).unwrap();
    table.ensure_exists().await.unwrap();
    let index = store.index_name("one").unwrap();
    let mine = index.strip_suffix("6f6e65").unwrap();
    fake.change(|data| {
        let found = data.indexes[index.as_bytes()].clone();
        let names = foreign_names().into_iter();
        let names = names.map(|name| [mine.as_bytes(), &name].concat());
        for name in names.chain([b"unrelated:\xff".to_vec()]) {
            data.indexes.insert(name, found.clone());
        }
    });
    let options = JsonMap::new();
    assert_eq!(store.list_collections(&options).await.unwrap(), ["one"]);
    assert!(store.collection_exists("one", &options).await.unwrap());
    assert!(!store.collection_exists("missing", &options).await.unwrap());
    store.delete_collection("one", &options).await.unwrap();
    assert_eq!(
        fake.texts("FT.DROPINDEX"),
        [format!("FT.DROPINDEX {index} DD")]
    );
}

#[tokio::test]
async fn test_namespace_names_preserve_persisted_format() {
    for (namespace, name, index, prefix) in [
        (
            "scope",
            "one",
            "af:vector:73636f7065:index:6f6e65",
            "af:vector:73636f7065:data:6f6e65:",
        ),
        (
            "a:b",
            "é",
            "af:vector:613a62:index:c3a9",
            "af:vector:613a62:data:c3a9:",
        ),
        (
            "é",
            "a:b",
            "af:vector:c3a9:index:613a62",
            "af:vector:c3a9:data:613a62:",
        ),
    ] {
        let fake = Fake::new().await;
        let mine = store(&fake, Storage::Hash).namespace(namespace).unwrap();
        assert_eq!(mine.index_name(name).unwrap(), index);
        assert_eq!(mine.key_prefix(name).unwrap(), prefix);
        let create = |index| {
            fake.run(&[
                "FT.CREATE",
                index,
                "ON",
                "HASH",
                "PREFIX",
                "1",
                "",
                "SCHEMA",
            ])
        };
        create(index);
        create(prefix);
        let options = JsonMap::new();
        assert_eq!(mine.list_collections(&options).await.unwrap(), [name]);
        let other = mine.namespace(&format!("{namespace}other")).unwrap();
        let found = other.list_collections(&options).await.unwrap();
        assert_eq!(found, Vec::<String>::new());
    }
}

#[tokio::test]
async fn test_store_lists_canonical_unicode_and_boundary_names() {
    for namespace in ["default", "a:b", "é"] {
        for name in ["one", "é", &"a".repeat(256), &"é".repeat(128)] {
            let fake = Fake::new().await;
            let store = store(&fake, Storage::Hash).namespace(namespace).unwrap();
            let table = Table::open(&store, name, definition()).unwrap();
            table.ensure_exists().await.unwrap();
            table.upsert_with(&[one()], &keep()).await.unwrap();
            let create = fake.commands("FT.CREATE").pop().unwrap();
            assert_eq!(show(&create[1..2]), store.index_name(name).unwrap());
            let key = format!("{}one", store.key_prefix(name).unwrap());
            assert_eq!(fake.keys(), [key]);
            let names = store.list_collections(&JsonMap::new()).await.unwrap();
            assert_eq!(names, [name]);
        }
    }
}

/// The error keeps the words of the server as its source. The text has only the code.
#[tokio::test]
async fn test_store_listing_propagates_redis_errors() {
    let fake = Fake::new().await;
    fake.once("FT._LIST", Trouble::Refuse("ERR denied"));
    let store = store(&fake, Storage::Hash);
    let error = store.list_collections(&JsonMap::new()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
    let source = std::error::Error::source(&error).unwrap();
    assert!(source.to_string().contains("denied"), "{source}");
}
