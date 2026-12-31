//! A program loads an older copy of the session. The answers of finished tasks stay until somebody clears them.

use crate::background::{Desk, Gate, Worker};

#[tokio::test]
async fn test_snapshot_restore_returns_real_result_not_lost() {
    let desk = Desk::new(&[&Worker::new("Worker").says("hello from worker")]).await;
    desk.start("Worker", "regression task").await;
    let running = desk.saved();
    desk.ended(1).await;
    assert_eq!(desk.next().await.results(1).await, "hello from worker");
    let restored = desk.restored(&running).await;
    assert_eq!(restored.results(1).await, "hello from worker");
}

#[tokio::test]
async fn test_snapshot_restore_preserves_error_text_for_failed_task() {
    let worker = Worker::new("Failer").fails("Agent execution failed");
    let desk = Desk::new(&[&worker]).await;
    desk.start("Failer", "failure regression").await;
    let running = desk.saved();
    desk.ended(1).await;
    desk.next().await.results(1).await;
    let restored = desk.restored(&running).await;
    let expected = "Task failed: Agent execution failed";
    assert_eq!(restored.results(1).await, expected);
}

#[tokio::test]
async fn test_snapshot_restore_preserves_error_text_for_cancelled_task() {
    let desk = Desk::new(&[&Worker::new("Slow").cancels()]).await;
    desk.start("Slow", "cancellation regression").await;
    let running = desk.saved();
    desk.ended(1).await;
    desk.next().await.results(1).await;
    let restored = desk.restored(&running).await;
    let expected = "Task failed: Task was canceled.";
    assert_eq!(restored.results(1).await, expected);
}

#[tokio::test]
async fn test_clear_completed_task_removes_entry_from_in_flight_tasks() {
    let desk = Desk::new(&[&Worker::new("Worker")]).await;
    desk.start("Worker", "clear test").await;
    let running = desk.saved();
    desk.ended(1).await;
    let next = desk.next().await;
    next.results(1).await;
    assert_eq!(next.clear(1).await, "Task 1 cleared.");
    let restored = desk.restored(&running).await;
    assert!(restored.results(1).await.contains("was lost"));
}

#[tokio::test]
async fn test_clear_completed_task_does_not_clear_in_flight_continuation() {
    let gate = Gate::default();
    let worker = Worker::new("Worker")
        .says("done")
        .says("again")
        .after(&gate);
    let desk = Desk::new(&[&worker]).await;
    desk.start("Worker", "task 1").await;
    desk.wait(&[1]).await;
    let completed = desk.saved();
    assert!(desk.go_on(1).await.contains("continued"));
    let restored = desk.restored(&completed).await;
    assert_eq!(restored.clear(1).await, "Task 1 cleared.");
    assert_eq!(desk.results(1).await, "Task 1 is still running.");
    worker.began(2).await;
    desk.release().await;
    assert!(worker.requests()[1].stop.is_stopped());
}
