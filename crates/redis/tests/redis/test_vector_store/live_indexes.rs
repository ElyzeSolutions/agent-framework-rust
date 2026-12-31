//! Tests of Python with a live server: indexes that somebody else changes.

use agent_framework_redis::redis::{Value as RedisValue, cmd};
use agent_framework_types::{ErrorKind, JsonMap};
use agent_framework_vectors::store::VectorStore;
use agent_framework_vectors::{Filter, List, Search};
use serde_json::json;
use uuid::Uuid;

use super::indexes::foreign_names;
use crate::records::{Live, STORAGES, definition, ids, keep, one, record, sized};

#[tokio::test]
async fn test_live_store_ignores_noncanonical_indexes() {
    for storage in STORAGES {
        let live = Live::new(storage).await;
        let table = live.made("one", definition()).await;
        table.upsert_with(&[one()], &keep()).await.unwrap();
        let index = live.store.index_name("one").unwrap();
        let mine = index.strip_suffix("6f6e65").unwrap().as_bytes();
        let foreign = format!("af-test-foreign:{}:", Uuid::new_v4());
        let names = foreign_names().into_iter();
        let names = names.map(|name| [mine, &name].concat());
        let names: Vec<_> = names
            .chain([[foreign.as_bytes(), b"\xff"].concat()])
            .collect();
        let key = format!("{foreign}one");
        let set = cmd("HSET").arg(&key).arg("text").arg("Foreign").clone();
        let _: i64 = live.raw(&set).await;
        for name in &names {
            let mut create = cmd("FT.CREATE");
            create.arg(name).arg(&["ON", "HASH", "PREFIX", "1"]);
            create.arg(&foreign).arg(&["SCHEMA", "text", "TEXT"]);
            let _: RedisValue = live.raw(&create).await;
        }

        let options = JsonMap::new();
        let store = &live.store;
        assert_eq!(store.list_collections(&options).await.unwrap(), ["one"]);
        assert!(store.collection_exists("one", &options).await.unwrap());
        assert!(!store.collection_exists("missing", &options).await.unwrap());
        store.delete_collection("one", &options).await.unwrap();
        let left = store.list_collections(&options).await.unwrap();
        assert_eq!(left, Vec::<String>::new());
        assert!(!store.collection_exists("one", &options).await.unwrap());
        let place = format!("{}one", store.key_prefix("one").unwrap());
        assert_eq!(live.dump(&place).await, None);
        // Each foreign index is still there, because the server can drop it.
        for name in &names {
            let _: RedisValue = live.raw(cmd("FT.DROPINDEX").arg(name)).await;
        }
        let kept: Vec<String> = live.raw(cmd("HGETALL").arg(&key)).await;
        assert_eq!(kept, ["text", "Foreign"]);
        live.forget(&key).await;
        live.clean().await;
    }
}

/// Another index at the place of the old one is a wrong value for each operation. Python wraps it for a delete.
#[tokio::test]
async fn test_live_warm_handle_rechecks_index() {
    for storage in STORAGES {
        for is_replaced in [false, true] {
            for operation in ["upsert", "get", "filtered_get", "delete", "search"] {
                let live = Live::new(storage).await;
                let table = live.made("lifecycle", definition()).await;
                table.upsert_with(&[one()], &keep()).await.unwrap();
                let place = format!("{}one", live.store.key_prefix("lifecycle").unwrap());
                let before = live.dump(&place).await;
                assert!(before.is_some());
                let index = live.store.index_name("lifecycle").unwrap();
                let _: RedisValue = live.raw(cmd("FT.DROPINDEX").arg(index)).await;
                if is_replaced {
                    live.made("lifecycle", sized(3)).await;
                }
                let error = match operation {
                    "upsert" => {
                        let changed = record("one", json!({ "text": "Changed" }));
                        table.upsert_with(&[changed], &keep()).await.unwrap_err()
                    }
                    "get" => table.get(["one"]).await.unwrap_err(),
                    "filtered_get" => {
                        let filter = Filter::eq("text", "Hello, world*");
                        table.list(List::new().filter(filter)).await.unwrap_err()
                    }
                    "delete" => table.delete(["one"]).await.unwrap_err(),
                    _ => table.search(Search::vector([1.0, 0.0])).await.unwrap_err(),
                };
                let (kind, text) = if is_replaced {
                    (ErrorKind::InvalidValue, "incompatible")
                } else {
                    (ErrorKind::Integration, "does not exist")
                };
                assert_eq!(error.kind(), kind, "{operation}");
                assert!(error.message().contains(text), "{operation}: {error}");
                assert_eq!(live.dump(&place).await, before, "{operation}");
                live.forget(&place).await;
                live.clean().await;
            }
        }
    }
}

#[tokio::test]
async fn test_live_schema_mismatch_is_nondestructive() {
    for storage in STORAGES {
        let live = Live::new(storage).await;
        let table = live.made("schema", definition()).await;
        table.upsert_with(&[one()], &keep()).await.unwrap();
        let other = live.open("schema", sized(3));
        let vectors = json!({ "vector": [1, 0, 0], "other_vector": [0, 1, 0] });
        let upsert = other.upsert_with(&[record("one", vectors)], &keep()).await;
        for error in [
            other.ensure_exists().await.unwrap_err(),
            other.ensure_deleted().await.unwrap_err(),
            upsert.unwrap_err(),
        ] {
            assert_eq!(error.kind(), ErrorKind::InvalidValue);
            assert!(error.message().contains("incompatible"), "{error}");
        }
        assert_eq!(ids(&table.get(["one"]).await.unwrap()), ["one"]);
        live.clean().await;
    }
}
