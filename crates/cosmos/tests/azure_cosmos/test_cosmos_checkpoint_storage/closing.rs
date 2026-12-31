//! The end of a storage. Rust has no block that closes at its end, so a program calls `close`.

use std::sync::Arc;

use agent_framework_cosmos::Credential;

use super::*;
use crate::test_cosmos_history_provider::{ENDPOINT, KEY};

fn owned(fake: &Fake) -> CosmosCheckpointStorage {
    let builder = CosmosCheckpointStorage::builder()
        .environment(Environment::empty())
        .endpoint(ENDPOINT)
        .transport(Arc::new(fake.clone()))
        .credential(Credential::key(KEY).unwrap());
    builder.database("db1").container(TABLE).build().unwrap()
}

#[tokio::test]
async fn test_close_closes_owned_client() {
    let fake = Fake::new();
    let storage = owned(&fake);
    storage.save(&checkpoint("cp-1")).await.unwrap();
    let requests = fake.seen().len();
    storage.close().await;
    storage.load("cp-1").await.unwrap_err();
    assert_eq!(fake.seen().len(), requests);
}

#[tokio::test]
async fn test_close_does_not_close_external_client() {
    let fake = Fake::new();
    let client = fake.client();
    let builder = CosmosCheckpointStorage::builder().client(Arc::clone(&client));
    let builder = builder.environment(Environment::empty());
    let storage = builder.database("db1").container(TABLE).build().unwrap();
    storage.close().await;
    client.create_database("still-open").await.unwrap();
}

#[tokio::test]
async fn test_context_manager_closes_owned_client() {
    let fake = Fake::new();
    let storage = owned(&fake);
    storage.close().await;
    storage.close().await;
    storage.save(&checkpoint("late")).await.unwrap_err();
    assert!(fake.seen().is_empty());
}
