//! A conversation goes on only from its last answer, for the same user, with the same workflow.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_framework_foundry_hosting::{
    ConflictKind, InvalidHostedRequest, StoreError, StoreErrorKind, TurnRequest, WorkflowConflict,
    WorkflowTurn,
};
use agent_framework_testkit::{Logs, in_time};
use serde_json::json;

use crate::flows::{
    Host, after, again, answer, conflict, counter, counting, finish, output, review, text_of,
    workflow,
};

fn add(value: i64) -> WorkflowTurn {
    WorkflowTurn::input(value)
}

/// One turn of the counter after another one.
async fn count(host: &Host, request: TurnRequest) -> i64 {
    let mut run = host.prepare(counting(), request).await.unwrap();
    let outputs = finish::<i64>(&mut run, add(1)).await.unwrap();
    assert_eq!(outputs.len(), 1);
    outputs[0]
}

#[tokio::test]
async fn test_exact_pairs_restore_state_and_reject_old_lineage() {
    let host = Host::new();
    let mut first = host.prepare(counting(), answer("one")).await.unwrap();
    assert_eq!(finish::<i64>(&mut first, add(2)).await.unwrap(), [2]);
    let checkpoint = first.checkpoint_id().unwrap();
    let request = after("two", "one");
    let mut second = host.prepare(counting(), request).await.unwrap();
    assert_eq!(second.checkpoint_id().unwrap(), checkpoint);
    assert_eq!(finish::<i64>(&mut second, add(3)).await.unwrap(), [5]);
    assert_ne!(second.checkpoint_id().unwrap(), checkpoint);

    let fork = host.prepare(counting(), after("fork", "one")).await;
    assert!(conflict(fork).contains("stale or forked"));
    let old = host.record("one").await.unwrap();
    assert_eq!(old["binding"]["checkpoint_id"], checkpoint);

    let head = host.head("one").await.unwrap();
    assert_eq!(
        head["binding"],
        host.record("two").await.unwrap()["binding"]
    );
    let mut replay = host.prepare(counting(), again("one")).await.unwrap();
    assert!(replay.has_finished_answer());
    assert_eq!(replay.snapshot(), Some(&output(&[2])));
    replay.check_recovery().unwrap();
    in_time(replay.claim()).await.unwrap();
    let mut events = in_time(replay.start(|run| run)).await.unwrap();
    assert!(in_time(events.next()).await.is_none());
    in_time(replay.commit(None)).await.unwrap();
    assert_eq!(host.head("one").await.unwrap(), head);
}

#[tokio::test]
async fn test_completed_response_replay_is_explicit_and_does_not_advance_the_head() {
    let host = Host::new();
    let make = || workflow(&review());
    let mut first = host.prepare(make(), answer("one")).await.unwrap();
    let turn = WorkflowTurn::input("review".to_owned());
    finish::<String>(&mut first, turn).await.unwrap();
    let before = host.head("one").await;
    let same = host.prepare(make(), answer("one")).await;
    assert!(conflict(same).contains("already exists"));

    let request = TurnRequest {
        replays_finished: true,
        ..answer("one")
    };
    let replay = host.prepare(make(), request).await.unwrap();
    assert!(replay.has_finished_answer());
    assert_eq!(replay.snapshot().unwrap()["output"], json!([]));
    assert_eq!(host.head("one").await, before);
}

#[tokio::test]
async fn test_superseded_cleanup_lags_one_turn_and_retries_a_failed_delete() {
    let logs = Logs::start();
    let host = Host::new().deletes_old();
    assert_eq!(count(&host, answer("one")).await, 1);
    assert_eq!(count(&host, after("two", "one")).await, 2);
    // The turn that "two" continues stays until the next claim.
    assert!(host.record("one").await.is_some());

    host.stores.hook(|line| async move {
        if line.starts_with("delete response-") {
            let text = "private cleanup detail";
            return Err(StoreError::new(StoreErrorKind::Unavailable, text));
        }
        Ok(())
    });
    assert_eq!(count(&host, after("three", "two")).await, 3);
    host.stores.unhook();
    assert!(host.record("one").await.is_some());
    assert_eq!(host.record("three").await.unwrap()["status"], "completed");
    let lines = logs.texts().join("\n");
    assert!(lines.contains("Failed to reclaim superseded native workflow state"));
    assert!(!lines.contains("private"));

    assert_eq!(count(&host, after("four", "three")).await, 4);
    assert!(host.record("one").await.is_none());
    assert!(host.record("two").await.is_none());
    assert!(host.record("three").await.is_some());
    assert_eq!(host.record("four").await.unwrap()["status"], "completed");
}

#[tokio::test]
async fn test_reclaim_leaves_a_request_that_read_the_head_before_the_claim_with_a_conflict() {
    let host = Host::new().deletes_old();
    count(&host, answer("one")).await;
    count(&host, after("two", "one")).await;
    let mut winner = host
        .prepare(counting(), after("three", "two"))
        .await
        .unwrap();
    winner.check_turn(add(1)).await.unwrap();

    // Another process claims the conversation after this request read the head.
    let winner = Arc::new(tokio::sync::Mutex::new(winner));
    let is_claimed = Arc::new(AtomicBool::new(false));
    host.stores.hook(move |line| {
        let (winner, is_claimed) = (Arc::clone(&winner), Arc::clone(&is_claimed));
        async move {
            let is_head = line.starts_with("get lineage-");
            if is_head && !is_claimed.swap(true, Ordering::SeqCst) {
                winner.lock().await.claim().await.unwrap();
            }
            Ok(())
        }
    });
    let mut late = host
        .prepare(counting(), after("late", "two"))
        .await
        .unwrap();
    late.check_turn(add(1)).await.unwrap();
    let lost = in_time(late.claim()).await;
    host.stores.unhook();
    assert!(conflict(lost).contains("Another request"));
    assert!(host.record("one").await.is_none());
    assert!(host.record("two").await.is_some());
}

#[tokio::test]
async fn test_state_is_kept_without_reclaim() {
    let host = Host::new();
    assert_eq!(count(&host, answer("one")).await, 1);
    assert_eq!(count(&host, after("two", "one")).await, 2);
    assert_eq!(count(&host, after("three", "two")).await, 3);
    for id in ["one", "two", "three"] {
        assert_eq!(host.record(id).await.unwrap()["status"], "completed");
    }
}

#[tokio::test]
async fn test_checkpoint_and_reply_scope_isolation() {
    let host = Host::new();
    let make = || workflow(&review());
    let mut first = host.prepare(make(), answer("one")).await.unwrap();
    let turn = WorkflowTurn::input("review".to_owned());
    finish::<String>(&mut first, turn).await.unwrap();
    for other in [host.of("other", "sandbox"), host.of("user", "other")] {
        let foreign = other.prepare(make(), after("two", "one")).await;
        let error = foreign.unwrap_err();
        let refusal = InvalidHostedRequest::find(&error).unwrap();
        assert!(refusal.message().contains("trusted scope"));
        let foreign = other.prepare(make(), again("one")).await;
        assert!(text_of(foreign).contains("unavailable"));
    }
}

#[tokio::test]
async fn test_graph_and_name_mismatch() {
    let named = |id: &str| TurnRequest {
        lineage_id: Some("invocations".to_owned()),
        ..answer(id)
    };
    let host = Host::new();
    let mut first = host.prepare(counting(), named("one")).await.unwrap();
    finish::<i64>(&mut first, add(1)).await.unwrap();
    let other_name = agent_framework_workflows::WorkflowBuilder::new(counter("counter"));
    let other_name = other_name.name("changed").build().unwrap();
    for changed in [workflow(&counter("changed")), other_name] {
        let error = host.prepare(changed, named("two")).await.unwrap_err();
        let found = WorkflowConflict::find(&error).unwrap();
        assert_eq!(found.kind(), ConflictKind::Continuation);
        assert!(found.message().contains("incompatible"));
    }
}
