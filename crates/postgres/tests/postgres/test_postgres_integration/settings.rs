use agent_framework_core::{Environment, Secret};
use agent_framework_postgres::PostgresStore;
use agent_framework_vectors::{Collection, Search};
use serde_json::{Value, json};

use super::{found, ids, with_database, write};
use crate::conftest::{Shape, record};

const VARIABLE: &str = "POSTGRES_CONNECTION_STRING";

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the address of a test database in POSTGRES_TEST_CONNECTION_STRING"]
async fn test_owned_pool_and_borrowed_pool_lifetimes() {
    with_database(|database| async move {
        let store = database.store();
        let open = |store: &PostgresStore| {
            Collection::<Value>::open(store, None, Shape::default().definition()).unwrap()
        };
        let documents = open(&store);
        documents.ensure_exists().await.unwrap();
        write(&documents, &[record("one", json!({}))]).await;
        // More callers than connections.
        let reads = (0..40).map(|_| documents.get(["one"]));
        for read in futures_util::future::join_all(reads).await {
            assert_eq!(read.unwrap().len(), 1);
        }
        drop(documents);
        let late = open(&store);
        assert_eq!(late.get(["one"]).await.unwrap().len(), 1);
        store.close().await;
        assert!(
            late.exists()
                .await
                .unwrap_err()
                .to_string()
                .contains("closed")
        );
        assert_eq!(open(&database.store()).get(["one"]).await.unwrap().len(), 1);
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the address of a test database in POSTGRES_TEST_CONNECTION_STRING"]
async fn test_settings_resolved_owned_connections() {
    with_database(|database| async move {
        let file = std::env::temp_dir().join(format!("{}.env", database.schema));
        std::fs::write(&file, format!("{VARIABLE}='{}'\n", database.address)).unwrap();
        let other = || Environment::empty().with(VARIABLE, "host=must_not_connect");
        let right = Environment::empty().with(VARIABLE, database.address.as_str());
        let start = PostgresStore::builder;
        for builder in [
            start().environment(right),
            start().environment(other()).env_file(&file),
            start()
                .environment(other())
                .connection_string(Secret::from(database.address.as_str())),
        ] {
            let store = builder.schema(database.schema.as_str()).build().unwrap();
            let definition = Shape::default().definition();
            let documents = Collection::<Value>::open(&store, None, definition).unwrap();
            documents.ensure_exists().await.unwrap();
            write(&documents, &[record("one", json!({}))]).await;
            assert_eq!(documents.get(["one"]).await.unwrap()[0]["id"], "one");
            let search = Search::vector(vec![1.0_f32, 0.0, 0.0]).score_threshold(0.0);
            assert_eq!(ids(&found(&documents, search).await), ["one"]);
        }
        std::fs::remove_file(file).unwrap();
    })
    .await;
}
