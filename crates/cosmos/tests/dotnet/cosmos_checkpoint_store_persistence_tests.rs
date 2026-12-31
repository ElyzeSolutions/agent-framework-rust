//! `CosmosCheckpointStorePersistenceTests.cs`

use agent_framework_core::types::ErrorKind;
use agent_framework_cosmos::{CosmosError, CosmosErrorKind};
use agent_framework_workflows::CheckpointStorage;
use serde_json::json;

use super::{checkpoint_after, checkpoints};
use crate::support::{Fake, Seen, Trouble};

/// A missing checkpoint is an error of the workflow. Another failure of the service stays what it is.
#[tokio::test]
async fn retrieve_checkpoint_async_only_translates_not_found_async() {
    let fake = Fake::new();
    let store = checkpoints(&fake);
    let error = store.load("missing-step").await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::WorkflowCheckpoint);
    assert!(error.message().contains("missing-step"), "{error}");

    fake.trouble(Seen::is_query, Trouble::Status(403, Vec::new()));
    let error = store.load("missing-step").await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Storage);
    let cause = error.downcast_ref::<CosmosError>().unwrap();
    assert_eq!(cause.kind(), CosmosErrorKind::Refused);
}

#[tokio::test]
async fn retrieve_index_async_binds_filters_and_returns_all_pages_in_order_async() {
    let fake = Fake::new();
    fake.set_page(1);
    let store = checkpoints(&fake);
    for (id, day) in [("second", 2), ("first", 1)] {
        let one = checkpoint_after(id, Some("parent-step"), day);
        store.save(&one).await.unwrap();
    }
    fake.forget();
    assert_eq!(store.list_ids("run").await.unwrap(), ["first", "second"]);
    let query = fake.queries().remove(0);
    let text = query.query();
    assert!(text.contains("c.workflow_name = @workflow_name"), "{text}");
    assert!(text.contains("ORDER BY c.timestamp ASC"), "{text}");
    assert!(!text.contains("previous_checkpoint_id"), "{text}");
    let name = json!({ "name": "@workflow_name", "value": "run" });
    assert_eq!(query.body["parameters"], json!([name]));

    fake.forget();
    let after = store.ids_after("run", "parent-step").await.unwrap();
    assert_eq!(after, ["first", "second"]);
    let query = fake.queries().remove(0);
    let text = query.query();
    let filter = "c.previous_checkpoint_id = @previous_checkpoint_id";
    assert!(text.contains(filter), "{text}");
    let parent = json!({ "name": "@previous_checkpoint_id", "value": "parent-step" });
    assert_eq!(query.body["parameters"], json!([name, parent]));
}

#[tokio::test]
async fn dispose_disables_operations_without_disposing_supplied_client_async() {
    let fake = Fake::new();
    let client = fake.client();
    let store = checkpoints(&fake);
    store.close().await;
    store.close().await;
    let one = checkpoint_after("step", None, 1);
    store.save(&one).await.unwrap_err();
    store.load("step").await.unwrap_err();
    store.list_ids("run").await.unwrap_err();
    store.ids_after("run", "step").await.unwrap_err();
    assert!(fake.seen().is_empty());
    client.create_database("still-open").await.unwrap();
}
