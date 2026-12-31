//! `FoundryJsonCheckpointStoreTests.cs`: the checkpoints of workflows in the state store, and the end of old ones.

use std::sync::Arc;

use agent_framework_core::types::ErrorKind;
use agent_framework_foundry_hosting::{
    CheckpointStores as _, FoundryCheckpoints, LocalStateStores, MemoryStateStores, StateStores,
    StoreError, StoreErrorKind, TurnRequest, WorkflowTurn, WriteRule,
};
use agent_framework_testkit::{Logs, in_time};
use agent_framework_workflows::{CheckpointStorage, WorkflowCheckpoint};
use serde_json::json;

use crate::flows::{Host, after, answer, counting, finish};
use crate::request::call;

fn context(stores: impl StateStores + 'static, id: &str) -> Arc<dyn CheckpointStorage> {
    let all = FoundryCheckpoints::new(Arc::new(stores));
    all.for_request(None, id, &call("call-1")).unwrap()
}

fn checkpoint() -> WorkflowCheckpoint {
    WorkflowCheckpoint::new("workflow", "hash")
}

#[tokio::test]
async fn retrieve_index_async_partitions_by_session_async() {
    let stores = MemoryStateStores::new();
    let (first, second) = (
        context(stores.clone(), "one"),
        context(stores.clone(), "two"),
    );
    let of_first = first.save(&checkpoint()).await.unwrap();
    let of_second = second.save(&checkpoint()).await.unwrap();
    assert_eq!(first.list_ids("workflow").await.unwrap(), [of_first]);
    assert_eq!(second.list_ids("workflow").await.unwrap(), [of_second]);
}

#[tokio::test]
async fn retrieve_checkpoint_async_checkpoint_of_another_session_throws_async() {
    let stores = MemoryStateStores::new();
    let id = context(stores.clone(), "one").save(&checkpoint()).await;
    let foreign = context(stores, "two").load(&id.unwrap()).await;
    assert_eq!(foreign.unwrap_err().kind(), ErrorKind::WorkflowCheckpoint);
}

/// .NET has a list of the checkpoints in one value, and two writers want to change it. Here each checkpoint is a value of its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn create_checkpoint_async_loses_the_index_race_retries_and_keeps_both_entries_async() {
    let folder = tempfile::tempdir().unwrap();
    let writers = (0..8).map(|_| {
        // Each request opens the store itself.
        let store = context(LocalStateStores::new(folder.path()), "one");
        tokio::spawn(async move { store.save(&checkpoint()).await.unwrap() })
    });
    let mut saved = Vec::new();
    for writer in writers.collect::<Vec<_>>() {
        saved.push(in_time(writer).await.unwrap());
    }
    let store = context(LocalStateStores::new(folder.path()), "one");
    let mut listed = store.list_ids("workflow").await.unwrap();
    saved.sort();
    listed.sort();
    assert_eq!(listed, saved);
}

/// A value that nobody can read stays where it is, and the conversation goes on with new checkpoints.
#[tokio::test]
async fn create_checkpoint_async_unusable_stored_index_indexes_new_checkpoint_async() {
    for value in [
        json!({}),
        json!({"checkpoint_id": 7}),
        json!({"entries": "x"}),
    ] {
        let stores = MemoryStateStores::new();
        let place = stores.open("checkpoints/one", None).await.unwrap();
        let value = value.as_object().unwrap().clone();
        place
            .put("broken", value, WriteRule::Always, None)
            .await
            .unwrap();
        let store = context(stores, "one");
        assert!(store.load("broken").await.is_err());
        let new = checkpoint();
        let id = store.save(&new).await.unwrap();
        assert_eq!(
            store.load(&id).await.unwrap().checkpoint_id,
            new.checkpoint_id
        );
    }
}

async fn turn(host: &Host, request: TurnRequest) {
    let mut run = host.prepare(counting(), request).await.unwrap();
    let outputs = finish::<i64>(&mut run, WorkflowTurn::input(1_i64)).await;
    assert_eq!(outputs.unwrap().len(), 1);
}

#[tokio::test]
async fn retrieve_checkpoint_async_leaves_other_sessions_alone_async() {
    let host = Host::new().deletes_old();
    turn(&host, answer("other-one")).await;
    turn(&host, after("other-two", "other-one")).await;
    for request in [answer("one"), after("two", "one"), after("three", "two")] {
        turn(&host, request).await;
    }
    assert!(host.record("one").await.is_none());
    // The other conversation has both of its turns, and it goes on.
    assert!(host.record("other-one").await.is_some());
    turn(&host, after("other-three", "other-two")).await;
}

#[tokio::test]
async fn retrieve_checkpoint_async_pruning_loses_a_race_does_not_warn_async() {
    let host = Host::new().deletes_old();
    turn(&host, answer("one")).await;
    turn(&host, after("two", "one")).await;
    let logs = Logs::start();
    host.stores.hook(|line| async move {
        if line.starts_with("delete response-") {
            let text = "another writer was faster";
            return Err(StoreError::new(StoreErrorKind::Changed, text));
        }
        Ok(())
    });
    turn(&host, after("three", "two")).await;
    host.stores.unhook();
    assert_eq!(logs.warnings(), [""; 0]);
    // The next turn deletes what stayed.
    assert!(host.record("one").await.is_some());
    turn(&host, after("four", "three")).await;
    assert!(host.record("one").await.is_none());
}
