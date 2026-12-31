//! `BackgroundAgentsProviderTests.cs`

use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::{ContextProvider as _, Session, ToolContext};
use agent_framework_harness::background::BackgroundTaskStatus;
use agent_framework_testkit::in_time;
use futures_util::FutureExt as _;
use futures_util::future::join_all;

use crate::background::{Desk, Gate, Worker, provider};
use crate::support::{instructions, turn};

#[tokio::test]
async fn default_instructions_contains_tool_reference_and_agent_list_async() {
    let worker = Worker::new("Research").description("Research agent");
    let turn = turn(&provider(&[&worker]), &Session::new()).await;
    let text = instructions(&turn);
    for part in [
        "background_agents_*",
        "background_agents_clear_completed_task",
        "Research",
        "Research agent",
    ] {
        assert!(text.contains(part), "{part}");
    }
}

#[tokio::test]
async fn custom_agent_list_builder_used_for_agent_list_async() {
    let provider = provider(&[&Worker::new("Research")]);
    let provider = provider.with_agent_list("Custom list: Research");
    let text = instructions(&turn(&provider, &Session::new()).await);
    assert!(text.contains("Custom list: Research"));
    assert!(!text.contains("Available background agents:"));
}

/// The running work has no key. It is not a part of the session.
#[tokio::test]
async fn state_keys_returns_expected_keys() {
    let desk = Desk::new(&[&Worker::slow("Research")]).await;
    desk.start("Research", "First task").await;
    let state = desk.session.state().unwrap();
    assert_eq!(state.keys().collect::<Vec<_>>(), [desk.provider.id()]);
}

#[tokio::test]
async fn get_all_tasks_returns_running_tasks_async() {
    let desk = Desk::new(&[&Worker::slow("Research")]).await;
    desk.start("Research", "AI research task").await;
    let text = desk.all().await;
    assert!(text.contains("- Task 1 [running] (Research): AI research task"));
}

#[tokio::test]
async fn get_all_tasks_shows_completed_tasks_async() {
    let desk = Desk::new(&[&Worker::new("Research")]).await;
    desk.start("Research", "AI research").await;
    desk.wait(&[1]).await;
    let text = desk.all().await;
    assert!(text.contains("- Task 1 [completed] (Research): AI research"));
}

/// Many calls of many threads. In .NET the wait for a new session lets them mix.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn start_background_task_concurrent_session_creation_retains_distinct_tasks_async() {
    let desk = Arc::new(Desk::new(&[&Worker::slow("Research")]).await);
    let starts = (0..128).map(|index| {
        let desk = Arc::clone(&desk);
        tokio::spawn(async move { desk.start("Research", &format!("task {index}")).await })
    });
    for said in in_time(join_all(starts)).await {
        assert!(said.unwrap().contains("started"));
    }
    let tasks = desk.provider.running_tasks(&desk.session).unwrap();
    let ids: Vec<_> = tasks.iter().map(|task| task.id).collect();
    assert_eq!(ids, Vec::from_iter(1..=128));
    let mut names: Vec<_> = tasks.iter().map(|task| &task.description).collect();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), 128);
    desk.release().await;
}

/// The waiter hears of the run that it waited for, as in Python. .NET says how the new run is.
#[tokio::test]
async fn wait_for_first_completion_stale_waiter_leaves_continuation_running_async() {
    let gates = <[Gate; 2]>::default();
    let worker = Worker::new("Research")
        .says("First result")
        .after(&gates[0]);
    let worker = worker.says("Second result").after(&gates[1]);
    let desk = Desk::new(&[&worker]).await;
    desk.start("Research", "First task").await;
    let mut wait = pin!(desk.wait(&[1]));
    assert!(wait.as_mut().now_or_never().is_none());
    gates[0].open();
    desk.ended(1).await;
    assert_eq!(desk.go_on(1).await, "Task 1 continued with new input.");
    assert_eq!(wait.await, "Task 1 finished with status: completed.");
    let task = &desk.provider.running_tasks(&desk.session).unwrap()[0];
    assert_eq!((&task.result_text, &task.error_text), (&None, &None));
    worker.began(2).await;
    assert!(!worker.requests()[1].stop.is_stopped());
    gates[1].open();
    desk.wait(&[1]).await;
    assert_eq!(desk.results(1).await, "Second result");
}

#[tokio::test]
async fn wait_for_first_completion_cancellation_leaves_task_running_async() {
    let gate = Gate::default();
    let worker = Worker::new("Research").says("done").after(&gate);
    let desk = Desk::new(&[&worker]).await;
    desk.start("Research", "First task").await;
    {
        // The run stops and drops the call.
        let context = ToolContext::default();
        let mut wait = pin!(desk.wait_with(&[1], context.clone()));
        assert!(wait.as_mut().now_or_never().is_none());
        context.stop.stop("enough");
    }
    let running = desk.provider.running_tasks(&desk.session).unwrap();
    assert_eq!(running.len(), 1);
    gate.open();
    let expected = "Task 1 finished with status: completed.";
    assert_eq!(desk.wait(&[1]).await, expected);
}

/// The run of the caller stays as it is: only its own list of tasks changes.
#[tokio::test]
async fn start_background_task_does_not_corrupt_current_run_context_async() {
    let desk = Desk::new(&[&Worker::slow("Research")]).await;
    desk.session.set("other", 1);
    let lease = desk.session.begin_run().unwrap();
    desk.start("Research", "test task").await;
    drop(lease);
    assert_eq!(desk.session.get::<i32>("other").unwrap(), Some(1));
    assert_eq!(desk.session.state().unwrap().len(), 2);
}

#[tokio::test]
async fn release_session_async_cancel_running_false_with_completed_task_succeeds_async() {
    let desk = Desk::new(&[&Worker::new("Research")]).await;
    desk.start("Research", "First task").await;
    desk.wait(&[1]).await;
    desk.provider.release_idle_session(&desk.session).unwrap();
    let said = desk.start("Research", "Second task").await;
    assert!(said.contains("being released"));
}

#[tokio::test]
async fn release_session_async_marks_running_tasks_as_failed_async() {
    let desk = Desk::new(&[&Worker::slow("Research")]).await;
    desk.start("Research", "First task").await;
    desk.release().await;
    assert!(desk.all().await.contains("[failed]"));
}

#[tokio::test]
async fn release_session_async_completed_but_unrefreshed_task_keeps_result_async() {
    let desk = Desk::new(&[&Worker::new("Research").says("Result 1")]).await;
    desk.start("Research", "First task").await;
    desk.ended(1).await;
    desk.release().await;
    assert_eq!(desk.entry(1).status, BackgroundTaskStatus::Completed);
    assert_eq!(desk.results(1).await, "Result 1");
}

/// Two threads. The task is started and then stopped, or it is refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn release_session_async_concurrent_with_start_leaves_no_registered_sessions_async() {
    for _ in 0..50 {
        let worker = Worker::slow("Research");
        let desk = Arc::new(Desk::new(&[&worker]).await);
        let other = Arc::clone(&desk);
        let start = tokio::spawn(async move { other.start("Research", "First task").await });
        let other = Arc::clone(&desk);
        let release = tokio::spawn(async move { other.release().await });
        let said = start.await.unwrap();
        release.await.unwrap();
        assert_eq!(desk.provider.running_tasks(&desk.session).unwrap(), []);
        for request in worker.requests() {
            assert!(request.stop.is_stopped(), "{said}");
        }
    }
}

/// A task that works on after the stop, and two callers that release its session.
async fn stubborn(gate: &Gate) -> Desk {
    let worker = Worker::new("Research")
        .says("done")
        .after(gate)
        .ignores_stop();
    let desk = Desk::new(&[&worker]).await;
    desk.start("Research", "First task").await;
    worker.began(1).await;
    desk
}

#[tokio::test]
async fn release_session_async_concurrent_releases_all_wait_for_cleanup_async() {
    let gate = Gate::default();
    let desk = stubborn(&gate).await;
    let mut first = pin!(desk.provider.release_session(&desk.session, Duration::MAX));
    let mut second = pin!(desk.provider.release_session(&desk.session, Duration::MAX));
    assert!(first.as_mut().now_or_never().is_none());
    assert!(second.as_mut().now_or_never().is_none());
    gate.open();
    let both = async { tokio::join!(first, second) };
    let (first, second) = in_time(both).await;
    first.unwrap();
    second.unwrap();
    assert_eq!(desk.results(1).await, "done");
}

#[tokio::test]
async fn release_session_async_concurrent_release_observes_own_cancellation_async() {
    let gate = Gate::default();
    let desk = stubborn(&gate).await;
    let mut first = pin!(desk.provider.release_session(&desk.session, Duration::MAX));
    assert!(first.as_mut().now_or_never().is_none());
    {
        let mut second = pin!(desk.provider.release_session(&desk.session, Duration::MAX));
        assert!(second.as_mut().now_or_never().is_none());
    }
    assert!(first.as_mut().now_or_never().is_none());
    gate.open();
    in_time(first).await.unwrap();
}

#[tokio::test]
async fn release_session_async_concurrent_release_does_not_inherit_first_caller_failure_async() {
    let desk = stubborn(&Gate::default()).await;
    let mut second = pin!(desk.provider.release_session(&desk.session, Duration::MAX));
    {
        let mut first = pin!(desk.provider.release_session(&desk.session, Duration::MAX));
        assert!(first.as_mut().now_or_never().is_none());
        assert!(second.as_mut().now_or_never().is_none());
    }
    in_time(second).await.unwrap();
    assert!(desk.results(1).await.contains("session was released"));
}
