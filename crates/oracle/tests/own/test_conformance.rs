//! The tests that each store runs, with a real server.

use std::time::Duration;

use agent_framework_oracle::OracleStore;
use agent_framework_vectors::conformance::Suite;

use crate::layer::Layer;

/// A store with the test database.
pub fn real_store() -> OracleStore {
    let setting = |name: &str| std::env::var(format!("ORACLE_TEST_{name}")).unwrap();
    let builder = OracleStore::builder().dsn(setting("DSN"));
    let builder = builder.user(setting("USER")).password(setting("PASSWORD"));
    builder.build().unwrap()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a test database in ORACLE_TEST_DSN, ORACLE_TEST_USER and ORACLE_TEST_PASSWORD"]
async fn a_real_server_passes_the_suite() {
    let (suite, store) = (Suite::new(), Layer(real_store()));
    let report = tokio::time::timeout(Duration::from_secs(300), suite.run(&store));
    report.await.unwrap().assert();
}
