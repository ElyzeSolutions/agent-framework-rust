//! Waiting for a task.

use std::pin::pin;
use std::time::Duration;

use agent_framework_core::Session;
use futures_util::FutureExt as _;

use crate::background::{Desk, Gate, Worker, provider};

/// The waiter does not run while the task goes on, as a task of another thread that is slow.
#[tokio::test]
async fn test_wait_does_not_finalize_a_continued_task() {
    for state in ["running", "completed", "finalized", "failed"] {
        for first in ["completed", "failed", "cancelled"] {
            let (gates, worker) = (<[Gate; 2]>::default(), Worker::new("Worker"));
            let (worker, first_result) = match first {
                "completed" => (worker.says("first result"), "first result"),
                "failed" => (worker.fails("first failed"), "Task failed: first failed"),
                _ => (worker.cancels(), "Task failed: Task was canceled."),
            };
            let worker = worker.after(&gates[0]);
            let worker = if state == "failed" {
                worker.fails("continuation failed")
            } else {
                worker.says("second result")
            };
            let worker = worker.after(&gates[1]);
            let desk = Desk::new(&[&worker]).await;
            desk.start("Worker", "first execution").await;
            let mut waiter = pin!(desk.wait(&[1]));
            assert!(waiter.as_mut().now_or_never().is_none());
            gates[0].open();
            desk.ended(1).await;
            assert_eq!(desk.results(1).await, first_result);
            assert!(desk.go_on(1).await.contains("continued"));
            worker.began(2).await;
            if state != "running" {
                gates[1].open();
                desk.ended(1).await;
            }
            if state == "finalized" {
                assert_eq!(desk.results(1).await, "second result");
            }
            let before = desk.saved();
            let status = if first == "completed" {
                "completed"
            } else {
                "failed"
            };
            assert_eq!(
                waiter.await,
                format!("Task 1 finished with status: {status}.")
            );
            assert_eq!(desk.saved(), before, "{state} {first}");
            gates[1].open();
            desk.ended(1).await;
            let expected = if state == "failed" {
                "Task failed: continuation failed"
            } else {
                "second result"
            };
            assert_eq!(desk.results(1).await, expected);
        }
    }
}

#[tokio::test]
async fn test_concurrent_waiters_report_the_same_completed_execution() {
    let gate = Gate::default();
    let worker = Worker::new("Worker").says("shared result").after(&gate);
    let desk = Desk::new(&[&worker]).await;
    desk.start("Worker", "shared").await;
    let mut waiters = pin!(async { tokio::join!(desk.wait(&[1]), desk.wait(&[1])) });
    assert!(waiters.as_mut().now_or_never().is_none());
    gate.open();
    let said = "Task 1 finished with status: completed.".to_owned();
    assert_eq!(waiters.await, (said.clone(), said));
    assert_eq!(desk.results(1).await, "shared result");
    assert_eq!(desk.clear(1).await, "Task 1 cleared.");
}

#[tokio::test]
async fn test_wait_for_first_completion() {
    let desk = Desk::new(&[&Worker::new("Fast").says("fast result")]).await;
    desk.start("Fast", "fast task").await;
    let said = desk.wait(&[1]).await;
    assert_eq!(said, "Task 1 finished with status: completed.");
}

#[tokio::test]
async fn test_wait_empty_task_ids() {
    let desk = Desk::new(&[&Worker::new("Worker")]).await;
    assert_eq!(desk.wait(&[]).await, "Error: No task IDs provided.");
}

#[tokio::test]
async fn test_wait_no_running_tasks() {
    let desk = Desk::new(&[&Worker::new("Worker")]).await;
    let expected = "Error: None of the specified task IDs correspond to running tasks.";
    assert_eq!(desk.wait(&[999]).await, expected);
}

#[tokio::test(start_paused = true)]
async fn test_wait_timeout_returns_without_stopping_task() {
    let provider = provider(&[&Worker::slow("Slow")]);
    let provider = provider.with_longest_wait(Duration::from_secs(7)).unwrap();
    let desk = Desk::of(&provider, &Session::new()).await;
    desk.start("Slow", "slow task").await;
    let start = tokio::time::Instant::now();
    let expected = "No background task completed within 7 seconds. The tasks are still running; call this tool again if you wish to \
                    continue waiting.";
    assert_eq!(desk.wait(&[1]).await, expected);
    assert_eq!(start.elapsed().as_secs(), 7);
    assert_eq!(desk.results(1).await, "Task 1 is still running.");
}

#[tokio::test]
async fn test_wait_blocks_for_running_task_and_ignores_finished() {
    let gate = Gate::default();
    let slow = Worker::new("Slow").says("slow done").after(&gate);
    let desk = Desk::new(&[&Worker::new("Fast").says("fast done"), &slow]).await;
    desk.start("Fast", "task 1").await;
    desk.ended(1).await;
    assert_eq!(desk.results(1).await, "fast done");
    desk.start("Slow", "task 2").await;
    let mut waiter = pin!(desk.wait(&[1, 2]));
    assert!(waiter.as_mut().now_or_never().is_none());
    gate.open();
    assert_eq!(waiter.await, "Task 2 finished with status: completed.");
    let expected = "Task 1 is not running; current status: completed.";
    assert_eq!(desk.wait(&[1]).await, expected);
}
