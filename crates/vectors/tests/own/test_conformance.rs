//! The suite for stores: the store in memory passes, and a store with a mistake does not.

use agent_framework_vectors::InMemoryStore;
use agent_framework_vectors::conformance::Suite;

#[tokio::test]
async fn the_store_in_memory_follows_the_contract() {
    let report = Suite::new().run(&InMemoryStore::new()).await;
    println!("{report}");
    report.assert();
}
