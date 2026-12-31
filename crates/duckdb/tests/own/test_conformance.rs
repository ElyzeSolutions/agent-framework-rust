//! The tests that each store runs, with a real database in memory.

use std::time::Duration;

use agent_framework_core::Environment;
use agent_framework_duckdb::DuckDbStore;
use agent_framework_vectors::Field;
use agent_framework_vectors::conformance::Suite;

#[tokio::test(flavor = "multi_thread")]
#[cfg_attr(
    not(feature = "driver"),
    ignore = "needs the feature `driver` and the library of DuckDB"
)]
async fn a_real_database_passes_the_suite() {
    let store = DuckDbStore::builder().environment(Environment::empty());
    let store = store.connection_string(":memory:").build().unwrap();
    let suite = Suite::new().adapt(|field| {
        if !field.is_indexed() && !field.is_full_text_indexed() {
            return field;
        }
        // The store makes no indexes for data.
        let ty = field.ty().unwrap().clone();
        Field::data(field.name(), ty).stored_as(field.storage_name())
    });
    let report = tokio::time::timeout(Duration::from_secs(300), suite.run(&store));
    report.await.unwrap().assert();
}
