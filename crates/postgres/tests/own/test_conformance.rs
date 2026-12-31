//! The tests that each store runs, with a real server.

use std::time::Duration;

use agent_framework_postgres::PostgresStore;
use agent_framework_vectors::Field;
use agent_framework_vectors::conformance::Suite;

/// The user can make tables in the schema `public`, and the database has the extension `vector`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the address of a test database in POSTGRES_TEST_CONNECTION_STRING"]
async fn a_real_server_passes_the_suite() {
    let address = std::env::var("POSTGRES_TEST_CONNECTION_STRING").unwrap();
    let store = PostgresStore::builder().connection_string(address);
    let store = store.build().unwrap();
    let suite = Suite::new().adapt(|field| {
        if !field.is_full_text_indexed() {
            return field;
        }
        // The store has no full text search.
        let ty = field.ty().unwrap().clone();
        let plain = Field::data(field.name(), ty).indexed();
        plain.stored_as(field.storage_name())
    });
    let report = tokio::time::timeout(Duration::from_secs(300), suite.run(&store));
    report.await.unwrap().assert();
}
