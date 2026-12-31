//! The end of all tasks of a session.

use std::pin::pin;
use std::time::Duration;

use agent_framework_core::Session;
use agent_framework_harness::background::BackgroundTaskStatus;
use futures_util::FutureExt as _;

use crate::background::{Desk, Gate, Worker, provider};

const SHORT: Duration = Duration::from_millis(50);

/// The number of the sessions that have a place for tasks.
fn places(desk: &Desk) -> String {
    let text = format!("{:?}", desk.provider);
    let (_, tasks) = text.split_once("sessions: ").unwrap();
    tasks.chars().take_while(char::is_ascii_digit).collect()
}

#[tokio::test]
async fn test_release_session_cancels_and_clears() {
    let worker = Worker::slow("Slow");
    let desk = Desk::new(&[&worker]).await;
    desk.start("Slow", "long running").await;
    worker.began(1).await;
    desk.release().await;
    assert!(worker.requests()[0].stop.is_stopped());
    assert_eq!(places(&desk), "0");
    assert_eq!(desk.entry(1).status, BackgroundTaskStatus::Failed);
}

#[tokio::test]
async fn test_release_session_raises_if_cancel_running_false() {
    let desk = Desk::new(&[&Worker::slow("Slow")]).await;
    desk.start("Slow", "long running").await;
    let refused = desk.provider.release_idle_session(&desk.session);
    let text = refused.unwrap_err().message().to_owned();
    assert!(text.contains("1 tasks still running"), "{text}");
    assert_eq!(places(&desk), "1");
    assert_eq!(desk.results(1).await, "Task 1 is still running.");
}

#[tokio::test]
async fn test_release_session_idempotent() {
    let desk = Desk::new(&[&Worker::new("Worker")]).await;
    let unknown = Session::with_id("non_existent_session");
    desk.provider
        .release_session(&unknown, SHORT)
        .await
        .unwrap();
    assert_eq!(unknown.state().unwrap().len(), 0);
    for _ in 0..2 {
        desk.release().await;
        desk.provider.release_idle_session(&desk.session).unwrap();
    }
}

#[tokio::test]
async fn test_release_session_isolation() {
    let provider = provider(&[&Worker::slow("Worker")]);
    let a = Desk::of(&provider, &Session::with_id("session_a")).await;
    let b = Desk::of(&provider, &Session::with_id("session_b")).await;
    a.start("Worker", "A").await;
    b.start("Worker", "B").await;
    a.release().await;
    assert_eq!(a.entry(1).status, BackgroundTaskStatus::Failed);
    assert_eq!(b.results(1).await, "Task 1 is still running.");
}

#[tokio::test]
async fn test_get_runtime_replaces_closed_runtime() {
    let desk = Desk::new(&[&Worker::new("Worker")]).await;
    desk.release().await;
    let next = desk.next().await;
    assert!(next.start("Worker", "new").await.contains("task 1 started"));
}

#[tokio::test]
async fn test_track_task_rejects_when_runtime_closed() {
    let worker = Worker::new("Worker");
    let desk = Desk::new(&[&worker]).await;
    desk.release().await;
    desk.start("Worker", "should not start").await;
    tokio::task::yield_now().await;
    assert_eq!(worker.runs(), 0);
}

#[tokio::test]
async fn test_start_task_returns_error_when_runtime_closed() {
    let desk = Desk::new(&[&Worker::new("Worker")]).await;
    desk.release().await;
    let said = desk.start("Worker", "should not start").await;
    let expected = "Error: Session is being released; cannot start a new background task.";
    assert_eq!(said, expected);
    assert_eq!(desk.all().await, "No tasks.");
}

#[tokio::test]
async fn test_tools_return_error_when_runtime_closed() {
    let desk = Desk::new(&[&Worker::new("Worker")]).await;
    desk.release().await;
    for said in [
        desk.wait(&[1]).await,
        desk.go_on(1).await,
        desk.clear(1).await,
    ] {
        assert!(said.contains("being released"), "{said}");
    }
}

/// The agent gets its time to stop, and then it is gone.
#[tokio::test(start_paused = true)]
async fn test_release_session_times_out_if_task_ignores_cancellation() {
    let gate = Gate::default();
    let worker = Worker::new("Worker")
        .says("late")
        .after(&gate)
        .ignores_stop();
    let desk = Desk::new(&[&worker]).await;
    desk.start("Worker", "stubborn").await;
    worker.began(1).await;
    let start = tokio::time::Instant::now();
    desk.provider
        .release_session(&desk.session, SHORT)
        .await
        .unwrap();
    assert_eq!(start.elapsed(), SHORT);
    assert_eq!(places(&desk), "0");
    gate.open();
    tokio::task::yield_now().await;
    let expected = "Task failed: Task was canceled because the session was released.";
    assert_eq!(desk.results(1).await, expected);
}

/// Python must also collect the error of such a task later. Here the task does not work on.
#[tokio::test(start_paused = true)]
async fn test_release_session_times_out_if_task_repeatedly_suppresses_cancellation() {
    let never = Gate::default();
    let worker = Worker::new("Worker")
        .fails("failed after release")
        .after(&never);
    let desk = Desk::new(&[&worker.ignores_stop()]).await;
    desk.start("Worker", "stubborn").await;
    let mut waiter = pin!(desk.wait(&[1]));
    assert!(waiter.as_mut().now_or_never().is_none());
    desk.provider
        .release_session(&desk.session, SHORT)
        .await
        .unwrap();
    never.open();
    // The task is gone, also for a call that still waits for it.
    assert_eq!(waiter.await, "Task 1 finished with status: failed.");
    assert!(desk.results(1).await.contains("session was released"));
}

/// The caller goes away. The release comes to its end all the same.
#[tokio::test]
async fn test_cancelled_release_session_still_retrieves_task_exceptions() {
    let never = Gate::default();
    let worker = Worker::new("Worker").fails("failed").after(&never);
    let desk = Desk::new(&[&worker.clone().ignores_stop()]).await;
    desk.start("Worker", "stubborn").await;
    worker.began(1).await;
    {
        let mut release = pin!(desk.provider.release_session(&desk.session, Duration::MAX));
        assert!(release.as_mut().now_or_never().is_none());
        assert!(
            desk.start("Worker", "late")
                .await
                .contains("being released")
        );
    }
    assert_eq!(places(&desk), "0");
    assert!(desk.results(1).await.contains("session was released"));
}

#[tokio::test]
async fn test_release_session_does_not_pop_replacement_runtime() {
    let gate = Gate::default();
    let worker = Worker::new("Worker").says("late").after(&gate).says("new");
    let desk = Desk::new(&[&worker.clone().ignores_stop()]).await;
    desk.start("Worker", "old").await;
    worker.began(1).await;
    let mut release = pin!(desk.provider.release_session(&desk.session, Duration::MAX));
    assert!(release.as_mut().now_or_never().is_none());
    let next = desk.next().await;
    next.start("Worker", "new").await;
    gate.open();
    release.await.unwrap();
    assert_eq!(places(&desk), "1");
    assert_eq!(
        next.wait(&[2]).await,
        "Task 2 finished with status: completed."
    );
    assert_eq!(next.results(2).await, "new");
}

#[tokio::test]
async fn test_release_session_skips_drain_when_no_pending_tasks() {
    let desk = Desk::new(&[&Worker::new("Worker")]).await;
    desk.start("Worker", "short").await;
    desk.ended(1).await;
    let release = desk.provider.release_session(&desk.session, Duration::MAX);
    release.now_or_never().unwrap().unwrap();
    assert_eq!(places(&desk), "0");
    assert_eq!(desk.results(1).await, "done");
}

#[tokio::test]
async fn test_release_session_clears_in_flight_tasks() {
    let desk = Desk::new(&[&Worker::new("Worker")]).await;
    desk.start("Worker", "release test").await;
    let running = desk.saved();
    desk.ended(1).await;
    assert_eq!(desk.results(1).await, "done");
    assert_eq!(places(&desk), "1");
    desk.release().await;
    let older = desk.restored(&running).await;
    assert!(older.results(1).await.contains("was lost"));
}
