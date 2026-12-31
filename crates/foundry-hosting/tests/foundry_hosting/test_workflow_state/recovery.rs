//! A turn that stopped in the middle goes on from its last saved answer, or never.

use std::sync::Arc;

use agent_framework_foundry_hosting::{
    FoundryCheckpointStore, StateStores, TurnRequest, WorkflowTurn,
};
use agent_framework_testkit::in_time;
use agent_framework_workflows::CheckpointStorage as _;
use serde_json::json;

use crate::flows::{
    Host, after, again, answer, conflict, countdown, counting, finish, key, output, read,
    read_round, text_of,
};

fn down() -> WorkflowTurn {
    WorkflowTurn::input(2_i64)
}

#[tokio::test]
async fn test_close_does_not_commit_and_abort_blocks_authority() {
    let host = Host::new();
    let mut run = host.prepare(countdown(), answer("one")).await.unwrap();
    run.check_turn(down()).await.unwrap();
    run.claim().await.unwrap();
    let mut events = run.start(|run| run).await.unwrap();
    read_round(&mut events).await;
    run.stage(output(&[2]), None, None).await.unwrap();
    drop(events);
    assert!(text_of(run.commit(None).await).contains("finalization"));
    in_time(run.abort()).await.unwrap();
    let recovered = host.prepare(countdown(), again("one")).await;
    assert!(conflict(recovered).contains("fresh workflow lineage"));
}

#[tokio::test]
async fn test_recovery_uses_exact_output_pair_not_newer_core_checkpoint() {
    let host = Host::new();
    let mut run = host.prepare(countdown(), answer("one")).await.unwrap();
    run.check_turn(down()).await.unwrap();
    run.claim().await.unwrap();
    let mut events = run.start(|run| run).await.unwrap();
    read_round(&mut events).await;
    run.stage(output(&[2]), None, None).await.unwrap();
    let paired = run.checkpoint_id().unwrap();
    read_round(&mut events).await;
    assert_ne!(run.checkpoint_id().unwrap(), paired);
    drop((events, run));

    let mut recovered = host.prepare(countdown(), again("one")).await.unwrap();
    assert_eq!(recovered.checkpoint_id().unwrap(), paired);
    assert_eq!(recovered.snapshot(), Some(&output(&[2])));
    recovered.check_recovery().unwrap();
    in_time(recovered.claim()).await.unwrap();
    let mut events = recovered.start(|run| run).await.unwrap();
    assert_eq!(read::<i64>(&mut events).await.unwrap(), [1, 0]);
    let all = output(&[2, 1, 0]);
    recovered.stage(all, None, None).await.unwrap();
    recovered.commit(None).await.unwrap();
}

#[tokio::test]
async fn test_checkpoint_mutation_and_foreign_pairing_fail() {
    let host = Host::new();
    let add = || WorkflowTurn::input(1_i64);
    let mut run = host.prepare(counting(), answer("one")).await.unwrap();
    finish::<i64>(&mut run, add()).await.unwrap();
    let id = run.checkpoint_id().unwrap();
    let scope = host.scope();
    let context = key("native", &format!("{}:one", scope.storage_key()));
    let stores: Arc<dyn StateStores> = Arc::new(host.stores.clone());
    let store = FoundryCheckpointStore::new(stores, Some(&scope), &context, None).unwrap();
    let mut checkpoint = store.load(&id).await.unwrap();
    checkpoint.state.insert("forged".to_owned(), true.into());
    store.save(&checkpoint).await.unwrap();
    let changed = host.prepare(counting(), after("two", "one")).await;
    assert!(text_of(changed).contains("does not match"));

    let mut fresh = host.prepare(counting(), answer("fresh")).await.unwrap();
    fresh.check_turn(add()).await.unwrap();
    fresh.claim().await.unwrap();
    let foreign = fresh.stage(output(&[0_i64; 0]), None, Some(&id)).await;
    assert!(text_of(foreign).contains("exact workflow turn"));
    in_time(fresh.abort()).await.unwrap();
}

#[tokio::test]
async fn test_missing_pair_cannot_replay_original_input() {
    let host = Host::new();
    let mut run = host.prepare(counting(), answer("one")).await.unwrap();
    run.check_turn(WorkflowTurn::input(1_i64)).await.unwrap();
    run.claim().await.unwrap();
    let recovered = host.prepare(counting(), again("one")).await;
    assert!(conflict(recovered).contains("start a fresh workflow lineage"));
    assert_eq!(host.record("one").await.unwrap()["status"], "blocked");
    assert_eq!(host.head("one").await.unwrap()["blocked"], true);
}

fn partial(conversation: Option<&str>) -> serde_json::Value {
    json!({
        "lineage_id": "one", "conversation_id": conversation, "binding": null, "response_id": "one",
        "owner": "interrupted-owner", "blocked": false,
    })
}

#[tokio::test]
async fn test_partial_claim_head_without_response_record_is_repaired_as_blocked() {
    let host = Host::new();
    host.put_partial_claim("lineage", "one", partial(None))
        .await;
    let recovered = host.prepare(counting(), again("one")).await;
    assert!(conflict(recovered).contains("start a fresh workflow lineage"));
    let record = host.record("one").await.unwrap();
    assert_eq!(record["status"], "blocked");
    assert_eq!(record["owner"], "interrupted-owner");
    assert_eq!(host.head("one").await.unwrap()["blocked"], true);
}

#[tokio::test(start_paused = true)]
async fn test_later_named_turn_repairs_partial_claim_head_without_waiting_forever() {
    let host = Host::new();
    let name = "named-conversation";
    host.put_partial_claim("conversation", name, partial(Some(name)))
        .await;
    let named = || TurnRequest {
        conversation_id: Some(name.to_owned()),
        ..answer("two")
    };
    let later = host.prepare(counting(), named()).await;
    assert!(conflict(later).contains("start a fresh workflow lineage"));
    let record = host.record("one").await.unwrap();
    assert_eq!(record["status"], "blocked");
    assert_eq!(record["owner"], "interrupted-owner");
    let blocked = host.prepare(counting(), named()).await;
    assert!(conflict(blocked).contains("start a fresh workflow lineage"));
}
