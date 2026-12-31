use agent_framework_core::telemetry::FreshProcess;
use agent_framework_vectors::{Generate, Search, UpsertOptions};

use crate::support::{FakeStore, Record};

/// In Python, turning a record into its stored form also counts. Here it is a part of writing and reading.
#[tokio::test]
async fn test_runtime_operations_mark_vector_store_feature_usage() {
    let process = FreshProcess::start();
    let store = FakeStore::new();
    let records = store.records();
    assert_eq!(process.token(), None);
    let check = |operation: &str| {
        assert_eq!(process.token().as_deref(), Some("v1.80000"), "{operation}");
        process.reset();
    };
    let record = Record::with_vector("one", "hello", &[1.0, 0.0]);
    let as_given = UpsertOptions {
        generate: Generate::None,
        ..UpsertOptions::new()
    };
    records.upsert_with(&[record], &as_given).await.unwrap();
    check("upsert");
    records.get(["one"]).await.unwrap();
    check("get");
    let _ = records.search(Search::vector([1.0, 0.0])).await.unwrap();
    check("search");
    records.delete(["one"]).await.unwrap();
    check("delete");
    records.exists().await.unwrap();
    check("exists");
    records.ensure_exists().await.unwrap();
    check("ensure_exists");
    records.ensure_deleted().await.unwrap();
    check("ensure_deleted");
}
