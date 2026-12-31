//! Canceling a task.

use agent_framework_a2a::server::AgentExecutor as _;

use super::*;

async fn cancel(task_id: &str, context_id: &str) -> Vec<Result<StreamResponse, A2AError>> {
    let executor = executor(&FakeAgent::saying("Hi"));
    let context = ExecutorContext {
        message: None,
        task_id: task_id.to_owned(),
        context_id: context_id.to_owned(),
        ..context("")
    };
    all(executor.cancel(context)).await
}

fn check_canceled(events: &[Result<StreamResponse, A2AError>], task_id: &str) {
    let [Ok(StreamResponse::StatusUpdate(update))] = events else {
        panic!("not one status: {events:?}");
    };
    assert_eq!(update.task_id, task_id);
    assert_eq!(update.status.state, TaskState::Canceled);
}

#[tokio::test]
async fn test_cancel_method_completes() {
    check_canceled(&cancel("task-123", "ctx-123").await, "task-123");
}

#[tokio::test]
async fn test_cancel_handles_different_contexts() {
    check_canceled(&cancel("task-1", "ctx-1").await, "task-1");
    check_canceled(&cancel("task-2", "ctx-2").await, "task-2");
}

#[tokio::test]
async fn test_cancel_raises_error_when_context_id_missing() {
    let events = cancel("task-123", "").await;
    let error = events[0].as_ref().unwrap_err();
    assert!(error.message.contains("Context ID"));
}
