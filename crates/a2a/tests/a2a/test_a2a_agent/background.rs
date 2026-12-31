//! Tasks for which the caller does not wait.

use agent_framework_a2a::protocol::*;
use agent_framework_core::types::OperationState;
use agent_framework_core::{AgentExt as _, RunRequest};
use serde_json::json;

use crate::remote::*;

#[tokio::test]
async fn test_working_task_emits_continuation_token() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(task("task-wip", "ctx-1", TaskState::Working));
    let answer = whole(&agent, background("Start long task")).await;
    let token = json!({"task_id": "task-wip", "context_id": "ctx-1"});
    assert_eq!(token_json(answer.continuation_token.as_ref()), token);
}

#[tokio::test]
async fn test_submitted_task_emits_continuation_token() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(task("task-sub", "test-context", TaskState::Submitted));
    let answer = whole(&agent, background("Submit task")).await;
    let token = token_json(answer.continuation_token.as_ref());
    assert_eq!(token["task_id"], "task-sub");
}

#[tokio::test]
async fn test_working_task_no_token_without_background() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(task("task-fg", "ctx-fg", TaskState::Working));
    let answer = agent.run("Foreground task").await.unwrap();
    assert_eq!(answer.continuation_token, None);
}

#[tokio::test]
async fn test_background_sets_return_immediately_on_request() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(task("task-bg", "test-context", TaskState::Working));
    whole(&agent, background("Background task")).await;
    let configuration = remote.request().configuration.unwrap();
    assert_eq!(configuration.return_immediately, Some(true));
}

#[tokio::test]
async fn test_foreground_does_not_set_return_immediately() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(done("task-fg2", &[("art-1", "Done")]));
    agent.run("Foreground task").await.unwrap();
    assert_eq!(remote.request().configuration, None);
}

#[tokio::test]
async fn test_streaming_background_does_not_set_return_immediately() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(done("task-sb", &[("art-1", "Streaming bg")]));
    streamed(&agent, background("Stream background")).await;
    assert_eq!(remote.calls(), ["stream"]);
    assert_eq!(remote.request().configuration, None);
}

/// Python goes from one client to the other. Here an agent that does not stream gets the message in the other call.
#[tokio::test]
async fn test_non_streaming_client_fallback_when_not_available() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.refuse_streams();
    remote.add(done("task-fb", &[("art-1", "Fallback result")]));
    let (_, answer) = streamed(&agent, RunRequest::new("Hello")).await;
    assert_eq!(remote.calls(), ["stream", "send"]);
    assert_eq!(answer.messages[0].text(), "Fallback result");
}

#[tokio::test]
async fn test_completed_task_has_no_continuation_token() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(done("task-done", &[("art-1", "Result")]));
    let answer = agent.run("Quick task").await.unwrap();
    assert_eq!(answer.continuation_token, None);
    assert_eq!(answer.messages.len(), 1);
    assert_eq!(answer.messages[0].text(), "Result");
}

#[tokio::test]
async fn test_streaming_emits_continuation_token() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(task("task-stream", "ctx-s", TaskState::Working));
    let (updates, _) = streamed(&agent, background("Stream task")).await;
    assert_eq!(updates.len(), 1);
    let token = json!({"task_id": "task-stream", "context_id": "ctx-s"});
    assert_eq!(token_json(updates[0].continuation_token.as_ref()), token);
}

#[tokio::test]
async fn test_resume_via_continuation_token() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(done("task-resume", &[("art-resume", "Resumed result")]));
    let answer = whole(&agent, follow("task-resume")).await;
    assert_eq!(remote.calls(), ["subscribe"]);
    assert_eq!(answer.messages.len(), 1);
    assert_eq!(answer.messages[0].text(), "Resumed result");
    assert_eq!(answer.continuation_token, None);
}

/// Follows a task in the background.
fn follow_on(task_id: &str) -> RunRequest {
    let mut request = follow(task_id);
    let switch = ("background".to_owned(), json!(true));
    request.options.extra.extend([switch]);
    request
}

#[tokio::test]
async fn test_resume_streaming_via_continuation_token() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(task("task-rs", "test-context", TaskState::Working));
    remote.add(done("task-rs", &[("art-rs", "Stream resumed")]));
    let (updates, _) = streamed(&agent, follow_on("task-rs")).await;
    assert_eq!(updates.len(), 2);
    let token = token_json(updates[0].continuation_token.as_ref());
    assert_eq!(token["task_id"], "task-rs");
    assert_eq!(updates[1].continuation_token, None);
    assert_eq!(updates[1].contents[0].as_text(), Some("Stream resumed"));
}

#[tokio::test]
async fn test_resume_streaming_terminal_task_clears_final_continuation_token() {
    for state in [
        TaskState::Completed,
        TaskState::Failed,
        TaskState::Canceled,
        TaskState::Rejected,
    ] {
        let remote = Remote::default();
        let agent = remote.agent().await;
        remote.add(task("task-rs-terminal", "test-context", TaskState::Working));
        let mut end = done("task-rs-terminal", &[("art", "Stream completed")]);
        end.status.state = state;
        remote.add(end);
        let (updates, answer) = streamed(&agent, follow_on("task-rs-terminal")).await;
        assert_eq!(updates.len(), 2);
        assert!(updates[0].continuation_token.is_some());
        assert_eq!(updates[1].continuation_token, None);
        assert_eq!(updates[1].operation_state, Some(OperationState::Terminal));
        assert_eq!(answer.continuation_token, None);
        assert_eq!(answer.finish_reason, None);
    }
}

#[tokio::test]
async fn test_streaming_terminal_status_without_message_clears_final_continuation_token() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(task("task-status-terminal", "ctx", TaskState::Working));
    remote.add(changed("task-status-terminal", TaskState::Completed, None));
    let (updates, answer) = streamed(&agent, follow_on("task-status-terminal")).await;
    assert_eq!(updates.len(), 2);
    assert!(updates[0].continuation_token.is_some());
    assert_eq!(updates[1].contents.len(), 0);
    assert_eq!(updates[1].operation_state, Some(OperationState::Terminal));
    assert_eq!(answer.continuation_token, None);
    assert_eq!(answer.finish_reason, None);
}

#[tokio::test]
async fn test_poll_task_in_progress() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.set_task(Ok(task("task-poll", "ctx-p", TaskState::Working)));
    let answer = agent.poll_task(&token("task-poll")).await.unwrap();
    let token = token_json(answer.continuation_token.as_ref());
    assert_eq!(token["task_id"], "task-poll");
}

#[tokio::test]
async fn test_poll_task_completed() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.set_task(Ok(done("task-poll-done", &[("art-poll", "Poll result")])));
    let answer = agent.poll_task(&token("task-poll-done")).await.unwrap();
    assert_eq!(answer.continuation_token, None);
    assert_eq!(answer.messages.len(), 1);
    assert_eq!(answer.messages[0].text(), "Poll result");
}
