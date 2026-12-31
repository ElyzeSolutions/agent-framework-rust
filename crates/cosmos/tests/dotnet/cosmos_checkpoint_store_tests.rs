//! `CosmosCheckpointStoreTests.cs`

use agent_framework_workflows::CheckpointStorage;

use super::{checkpoint_after, checkpoints};
use crate::support::Fake;

#[tokio::test]
async fn retrieve_index_async_with_parent_filter_returns_filtered_results_async() {
    let store = checkpoints(&Fake::new());
    for (id, parent, day) in [
        ("parent", None, 1),
        ("child-1", Some("parent"), 2),
        ("child-2", Some("parent"), 3),
        ("orphan", None, 4),
    ] {
        let one = checkpoint_after(id, parent, day);
        store.save(&one).await.unwrap();
    }
    assert_eq!(store.list_ids("run").await.unwrap().len(), 4);
    let children = store.ids_after("run", "parent").await.unwrap();
    assert_eq!(children, ["child-1", "child-2"]);
}
