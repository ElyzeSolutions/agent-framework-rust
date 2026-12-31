//! Two runs of one task, or two tasks with one number, are never mixed.

use agent_framework_harness::background::BackgroundTaskInfo;
use serde_json::json;

use crate::background::{Desk, Gate, Worker};

const LOST: &str = "Task state was lost (reference unavailable).";

#[test]
fn test_task_info_execution_id_round_trip_and_legacy_state() {
    let mut saved = json!({"id": 1, "agent_name": "A", "description": "d", "status": "running"});
    let old: BackgroundTaskInfo = serde_json::from_value(saved.clone()).unwrap();
    assert_eq!((json!(old), old.execution_id), (saved.clone(), None));
    saved["execution_id"] = json!("abc");
    let new: BackgroundTaskInfo = serde_json::from_value(saved.clone()).unwrap();
    assert_eq!(
        (json!(new), new.execution_id.as_deref()),
        (saved, Some("abc"))
    );
}

#[tokio::test]
async fn test_every_execution_gets_a_distinct_execution_id() {
    let worker = Worker::new("Worker")
        .says("first result")
        .says("second result");
    let desk = Desk::new(&[&worker]).await;
    desk.start("Worker", "t").await;
    let first = desk.entry(1).execution_id.unwrap();
    desk.wait(&[1]).await;
    desk.go_on(1).await;
    assert_ne!(desk.entry(1).execution_id.unwrap(), first);
}

#[tokio::test]
async fn test_restored_running_snapshot_does_not_receive_continuation_outcome() {
    for fails in [false, true] {
        let worker = Worker::new("Worker").says("first result");
        let (worker, expected) = if fails {
            (worker.fails("run 1 failed"), "Task failed: run 1 failed")
        } else {
            (worker.says("second result"), "second result")
        };
        let desk = Desk::new(&[&worker]).await;
        desk.start("Worker", "t").await;
        let stale = desk.saved();
        desk.ended(1).await;
        assert_eq!(desk.results(1).await, "first result");
        desk.go_on(1).await;
        desk.ended(1).await;
        assert_eq!(desk.restored(&stale).await.results(1).await, LOST);
        assert_eq!(desk.results(1).await, expected);
    }
}

#[tokio::test]
async fn test_restored_running_snapshot_does_not_wait_on_continuation() {
    let gate = Gate::default();
    let worker = Worker::new("Worker")
        .says("first result")
        .says("second result");
    let desk = Desk::new(&[&worker.after(&gate)]).await;
    desk.start("Worker", "t").await;
    let stale = desk.saved();
    desk.ended(1).await;
    desk.results(1).await;
    desk.go_on(1).await;
    let restored = desk.restored(&stale).await;
    let expected = "Task 1 is not running; current status: lost.";
    assert_eq!(restored.wait(&[1]).await, expected);
    assert_eq!(desk.results(1).await, "Task 1 is still running.");
    gate.open();
    let expected = "Task 1 finished with status: completed.";
    assert_eq!(desk.wait(&[1]).await, expected);
    assert_eq!(desk.results(1).await, "second result");
}

#[tokio::test]
async fn test_continue_from_stale_snapshot_is_rejected() {
    for is_completed in [false, true] {
        let gate = Gate::default();
        let worker = Worker::new("Worker").says("first result");
        let worker = worker
            .says("second result")
            .after(&gate)
            .says("third result");
        let desk = Desk::new(&[&worker]).await;
        desk.start("Worker", "t").await;
        desk.wait(&[1]).await;
        let completed = desk.saved();
        desk.go_on(1).await;
        if is_completed {
            gate.open();
            desk.ended(1).await;
        }
        let said = desk.restored(&completed).await.go_on(1).await;
        let expected = "Error: Task 1 was continued from another copy of this session";
        assert!(said.starts_with(expected), "{said}");
        gate.open();
        desk.ended(1).await;
        assert_eq!(desk.results(1).await, "second result");
        assert_eq!(worker.runs(), 2);
    }
}

#[tokio::test]
async fn test_clear_from_stale_snapshot_keeps_other_execution() {
    let worker = Worker::new("Worker")
        .says("first result")
        .says("second result");
    let desk = Desk::new(&[&worker]).await;
    desk.start("Worker", "t").await;
    desk.wait(&[1]).await;
    let completed = desk.saved();
    desk.go_on(1).await;
    desk.ended(1).await;
    let restored = desk.restored(&completed).await;
    assert_eq!(restored.clear(1).await, "Task 1 cleared.");
    let unread = desk.saved();
    assert_eq!(desk.results(1).await, "second result");
    assert_eq!(desk.clear(1).await, "Task 1 cleared.");
    assert_eq!(desk.restored(&unread).await.results(1).await, LOST);
}

#[tokio::test]
async fn test_start_after_rollback_does_not_reuse_tracked_task_id() {
    let gate = Gate::default();
    let worker = Worker::new("Worker").says("original result").after(&gate);
    let desk = Desk::new(&[&worker.says("replacement result")]).await;
    let before = desk.saved();
    desk.start("Worker", "original").await;
    let after = desk.saved();
    // The run that started first must also begin first, because the answers have an order.
    tokio::task::yield_now().await;
    let rolled_back = desk.restored(&before).await;
    let said = rolled_back.start("Worker", "replacement").await;
    assert_eq!(said, "Background task 2 started on agent 'Worker'.");
    rolled_back.ended(2).await;
    assert_eq!(rolled_back.results(2).await, "replacement result");
    let restored = desk.restored(&after).await;
    assert_eq!(restored.results(1).await, "Task 1 is still running.");
    gate.open();
    restored.ended(1).await;
    assert_eq!(restored.results(1).await, "original result");
}

#[tokio::test]
async fn test_start_after_rollback_and_clear_does_not_reuse_task_id() {
    let desk = Desk::new(&[&Worker::new("Worker")]).await;
    let before = desk.saved();
    desk.start("Worker", "t1").await;
    desk.wait(&[1]).await;
    assert_eq!(desk.clear(1).await, "Task 1 cleared.");
    let rolled_back = desk.restored(&before).await;
    let said = rolled_back.start("Worker", "t2").await;
    assert_eq!(said, "Background task 2 started on agent 'Worker'.");
}

#[tokio::test]
async fn test_snapshot_from_released_runtime_never_matches_a_new_execution() {
    let worker = Worker::new("Worker")
        .says("original result")
        .after(&Gate::default());
    let worker = worker.says("replacement result");
    let desk = Desk::new(&[&worker]).await;
    let before = desk.saved();
    desk.start("Worker", "original").await;
    let after = desk.saved();
    worker.began(1).await;
    desk.release().await;
    let rolled_back = desk.restored(&before).await;
    let said = rolled_back.start("Worker", "replacement").await;
    assert_eq!(said, "Background task 1 started on agent 'Worker'.");
    rolled_back.ended(1).await;
    assert_eq!(desk.restored(&after).await.results(1).await, LOST);
}

#[tokio::test]
async fn test_concurrent_stale_clear_and_continuation_keep_continuation_tracked() {
    for continue_first in [true, false] {
        let gate = Gate::default();
        let worker = Worker::new("Worker").says("first result");
        let worker = worker.says("second result").after(&gate);
        let desk = Desk::new(&[&worker]).await;
        desk.start("Worker", "t").await;
        desk.wait(&[1]).await;
        let restored = desk.restored(&desk.saved()).await;
        let (continued, cleared) = if continue_first {
            tokio::join!(desk.go_on(1), restored.clear(1))
        } else {
            let (cleared, continued) = tokio::join!(restored.clear(1), desk.go_on(1));
            (continued, cleared)
        };
        assert_eq!(cleared, "Task 1 cleared.");
        if continue_first {
            assert_eq!(continued, "Task 1 continued with new input.");
            worker.began(2).await;
            desk.release().await;
            assert!(worker.requests()[1].stop.is_stopped());
        } else {
            let expected = "Error: Session for task 1 is no longer available.";
            assert_eq!(continued, expected);
            assert_eq!(worker.runs(), 1);
        }
    }
}

#[tokio::test]
async fn test_concurrent_stale_result_read_and_continuation_never_crosses_executions() {
    for read_first in [true, false] {
        let worker = Worker::new("Worker")
            .says("first result")
            .says("second result");
        let desk = Desk::new(&[&worker]).await;
        desk.start("Worker", "t").await;
        let stale = desk.saved();
        desk.ended(1).await;
        desk.results(1).await;
        let restored = desk.restored(&stale).await;
        // The run before the calls already read the first answer, so take the entry back to what it was.
        restored.session.set(
            "background_agents",
            stale["state"]["background_agents"].clone(),
        );
        let result = if read_first {
            tokio::join!(restored.results(1), desk.go_on(1)).0
        } else {
            tokio::join!(desk.go_on(1), restored.results(1)).1
        };
        assert_eq!(result, if read_first { "first result" } else { LOST });
        desk.ended(1).await;
        assert_eq!(restored.results(1).await, result);
        assert_eq!(desk.results(1).await, "second result");
    }
}
