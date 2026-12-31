//! `test_harness_background_agents.py`

mod identity;
mod releases;
mod snapshots;
mod waits;

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::{Agent, ContextProvider as _, Session};
use agent_framework_harness::BackgroundAgentsProvider;
use agent_framework_harness::background::{BackgroundTaskInfo, BackgroundTaskStatus};
use serde_json::{Value, json};

use crate::background::{Desk, Worker, provider};
use crate::support::{instructions, names, tool, turn};

/// The error for these agents.
fn refused(workers: &[Worker]) -> String {
    let agents = workers
        .iter()
        .map(|it| Arc::new(it.clone()) as Arc<dyn Agent>);
    let refused = BackgroundAgentsProvider::new(agents);
    refused.unwrap_err().message().to_owned()
}

#[test]
fn test_constructor_requires_at_least_one_agent() {
    assert!(refused(&[]).contains("At least one background agent"));
}

#[test]
fn test_constructor_requires_agent_names() {
    for name in ["", "  "] {
        assert!(refused(&[Worker::new(name)]).contains("non-empty name"));
    }
}

#[test]
fn test_constructor_rejects_duplicate_names() {
    let text = refused(&[Worker::new("Research"), Worker::new("research")]);
    assert!(text.contains("Duplicate background agent name"));
}

#[test]
fn test_constructor_valid_agents() {
    let provider = provider(&[&Worker::new("Alpha"), &Worker::new("Beta")]);
    assert_eq!(provider.id(), "background_agents");
}

#[test]
fn test_constructor_custom_source_id() {
    let provider = provider(&[&Worker::new("Agent1")]).with_id("custom_bg");
    assert_eq!(provider.id(), "custom_bg");
}

#[test]
fn test_constructor_uses_default_wait_timeout() {
    let usual = BackgroundAgentsProvider::LONGEST_WAIT;
    assert_eq!(usual, Duration::from_secs(300));
}

/// A time cannot be negative or no number. Parts of a second are allowed.
#[test]
fn test_constructor_rejects_invalid_wait_timeout() {
    let provider = provider(&[&Worker::new("Worker")]);
    let refused = provider.with_longest_wait(Duration::ZERO).unwrap_err();
    assert!(refused.message().contains("must not be zero"));
}

#[tokio::test]
async fn test_before_run_injects_six_tools() {
    let desk = Desk::new(&[&Worker::new("Worker")]).await;
    let expected = [
        "background_agents_start_task",
        "background_agents_wait_for_first_completion",
        "background_agents_get_task_results",
        "background_agents_get_all_tasks",
        "background_agents_continue_task",
        "background_agents_clear_completed_task",
    ];
    assert_eq!(names(&desk.turn), expected);
}

#[tokio::test]
async fn test_wait_timeout_is_not_model_settable() {
    let desk = Desk::new(&[&Worker::new("Worker")]).await;
    let wait = tool(&desk.turn, "background_agents_wait_for_first_completion");
    let spec = wait.spec();
    let properties = spec.parameters["properties"].as_object().unwrap();
    assert_eq!(properties.keys().collect::<Vec<_>>(), ["task_ids"]);
    for part in [
        "configured timeout expires",
        "tasks remain running",
        "called again",
    ] {
        assert!(spec.description.contains(part), "{part}");
    }
}

#[tokio::test]
async fn test_before_run_injects_instructions() {
    let worker = Worker::new("ResearchBot").description("Does research");
    let turn = turn(&provider(&[&worker]), &Session::new()).await;
    let text = instructions(&turn);
    assert!(text.contains("- ResearchBot: Does research"));
    assert!(!text.contains("{background_agents}"));
}

#[tokio::test]
async fn test_start_task_success() {
    let desk = Desk::new(&[&Worker::new("Worker").says("result")]).await;
    let said = desk.start("Worker", "test task").await;
    assert_eq!(said, "Background task 1 started on agent 'Worker'.");
}

#[tokio::test]
async fn test_start_task_unknown_agent() {
    let desk = Desk::new(&[&Worker::new("Worker")]).await;
    let said = desk.start("NonExistent", "test").await;
    let expected =
        "Error: No background agent found with name 'NonExistent'. Available agents: Worker";
    assert_eq!(said, expected);
}

#[tokio::test]
async fn test_start_task_increments_ids() {
    let desk = Desk::new(&[&Worker::new("Worker")]).await;
    assert!(
        desk.start("Worker", "first")
            .await
            .contains("task 1 started")
    );
    assert!(
        desk.start("Worker", "second")
            .await
            .contains("task 2 started")
    );
}

#[tokio::test]
async fn test_get_all_tasks_empty() {
    let desk = Desk::new(&[&Worker::new("Worker")]).await;
    assert_eq!(desk.all().await, "No tasks.");
}

#[tokio::test]
async fn test_get_all_tasks_shows_tasks() {
    let desk = Desk::new(&[&Worker::slow("Worker")]).await;
    desk.start("Worker", "my task").await;
    assert_eq!(
        desk.all().await,
        "Tasks:\n- Task 1 [running] (Worker): my task"
    );
}

#[tokio::test]
async fn test_get_task_results_completed() {
    let desk = Desk::new(&[&Worker::new("Worker").says("the answer")]).await;
    desk.start("Worker", "test").await;
    desk.wait(&[1]).await;
    assert_eq!(desk.results(1).await, "the answer");
}

#[tokio::test]
async fn test_get_task_results_running() {
    let desk = Desk::new(&[&Worker::slow("Slow")]).await;
    desk.start("Slow", "slow task").await;
    assert_eq!(desk.results(1).await, "Task 1 is still running.");
}

#[tokio::test]
async fn test_get_task_results_failed() {
    let broken = Worker::new("Broken").fails("Agent execution failed");
    let desk = Desk::new(&[&broken]).await;
    desk.start("Broken", "will fail").await;
    assert_eq!(
        desk.wait(&[1]).await,
        "Task 1 finished with status: failed."
    );
    let expected = "Task failed: Agent execution failed";
    assert_eq!(desk.results(1).await, expected);
}

#[tokio::test]
async fn test_get_task_results_not_found() {
    let desk = Desk::new(&[&Worker::new("Worker")]).await;
    assert_eq!(desk.results(999).await, "Error: No task found with ID 999.");
}

#[tokio::test]
async fn test_continue_task_after_completion() {
    let desk = Desk::new(&[&Worker::new("Worker").says("first result")]).await;
    desk.start("Worker", "continuable").await;
    desk.wait(&[1]).await;
    assert_eq!(desk.go_on(1).await, "Task 1 continued with new input.");
}

#[tokio::test]
async fn test_continue_task_still_running() {
    let desk = Desk::new(&[&Worker::slow("Slow")]).await;
    desk.start("Slow", "running").await;
    assert!(desk.go_on(1).await.contains("is still running"));
}

#[tokio::test]
async fn test_continue_task_not_found() {
    let desk = Desk::new(&[&Worker::new("Worker")]).await;
    assert_eq!(desk.go_on(999).await, "Error: No task found with ID 999.");
}

#[tokio::test]
async fn test_clear_completed_task() {
    let desk = Desk::new(&[&Worker::new("Worker")]).await;
    desk.start("Worker", "clearable").await;
    desk.wait(&[1]).await;
    assert_eq!(desk.clear(1).await, "Task 1 cleared.");
    assert_eq!(desk.all().await, "No tasks.");
}

#[tokio::test]
async fn test_clear_running_task_error() {
    let desk = Desk::new(&[&Worker::slow("Slow")]).await;
    desk.start("Slow", "still going").await;
    assert!(desk.clear(1).await.contains("is still running"));
    assert!(desk.all().await.contains("still going"));
}

#[tokio::test]
async fn test_clear_not_found() {
    let desk = Desk::new(&[&Worker::new("Worker")]).await;
    assert_eq!(desk.clear(999).await, "Error: No task found with ID 999.");
}

#[test]
fn test_task_info_serialization() {
    let saved = json!({
        "id": 1, "agent_name": "Worker", "description": "test task", "status": "completed", "result_text": "hello",
    });
    let info: BackgroundTaskInfo = serde_json::from_value(saved.clone()).unwrap();
    assert_eq!((info.id, &*info.agent_name), (1, "Worker"));
    assert_eq!(info.status, BackgroundTaskStatus::Completed);
    assert_eq!(info.result_text.as_deref(), Some("hello"));
    assert_eq!(info.error_text, None);
    assert_eq!(json!(info), saved);
}

#[test]
fn test_task_status_enum_values() {
    let all = [
        (BackgroundTaskStatus::Running, "running"),
        (BackgroundTaskStatus::Completed, "completed"),
        (BackgroundTaskStatus::Failed, "failed"),
        (BackgroundTaskStatus::Lost, "lost"),
    ];
    for (status, name) in all {
        assert_eq!((status.as_str(), json!(status)), (name, Value::from(name)));
    }
}
