//! The tests that each store runs, with a real server.

use std::time::Duration;

use agent_framework_sql_server::SqlServerStore;
use agent_framework_vectors::conformance::Suite;
use agent_framework_vectors::{Field, FieldType};

/// The user can make tables in the schema `dbo`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the address of a test database in SQL_SERVER_TEST_CONNECTION_STRING"]
async fn a_real_server_passes_the_suite() {
    let address = std::env::var("SQL_SERVER_TEST_CONNECTION_STRING").unwrap();
    let store = SqlServerStore::builder().connection_string(address);
    let store = store.build().unwrap();
    let suite = Suite::new().adapt(|field| {
        let is_list = matches!(field.ty(), Some(FieldType::List(_) | FieldType::Json));
        if !field.is_indexed() && !field.is_full_text_indexed() {
            return field;
        }
        // The store has no full text search, and the server has no index for lists.
        let ty = field.ty().unwrap().clone();
        let plain = Field::data(field.name(), ty).stored_as(field.storage_name());
        if is_list { plain } else { plain.indexed() }
    });
    let report = tokio::time::timeout(Duration::from_secs(300), suite.run(&store));
    report.await.unwrap().assert();
}
