//! What a task says while it works.

use agent_framework_a2a::protocol::*;
use agent_framework_core::types::{AgentResponseUpdate, Role as OwnRole};
use agent_framework_core::{AgentExt as _, RunRequest};

use crate::remote::*;

const WORKING: TaskState = TaskState::Working;

async fn updates_of(remote: &Remote) -> Vec<AgentResponseUpdate> {
    let agent = remote.agent().await;
    streamed(&agent, RunRequest::new("Hello")).await.0
}

fn texts(updates: &[AgentResponseUpdate]) -> Vec<String> {
    updates.iter().map(AgentResponseUpdate::text).collect()
}

#[tokio::test]
async fn test_streaming_working_updates_yield_message_content() {
    let remote = Remote::default();
    remote.add(doing("task-w", "ctx-w", WORKING, "Processing step 1..."));
    remote.add(doing("task-w", "ctx-w", WORKING, "Processing step 2..."));
    remote.add(done("task-w", &[("art-w", "Final result")]));
    let expected = [
        "Processing step 1...",
        "Processing step 2...",
        "Final result",
    ];
    assert_eq!(texts(&updates_of(&remote).await), expected);
}

#[tokio::test]
async fn test_streaming_single_working_update_with_message() {
    let remote = Remote::default();
    remote.add(doing("task-s", "ctx-s", WORKING, "Thinking..."));
    remote.add(done("task-s", &[("art-s", "Done")]));
    let updates = updates_of(&remote).await;
    assert_eq!(texts(&updates), ["Thinking...", "Done"]);
    assert_eq!(updates[0].role, Some(OwnRole::ASSISTANT));
}

#[tokio::test]
async fn test_streaming_working_update_without_message_is_skipped() {
    let remote = Remote::default();
    remote.add(task("task-n", "ctx-n", WORKING));
    remote.add(done("task-n", &[("art-n", "Result")]));
    assert_eq!(texts(&updates_of(&remote).await), ["Result"]);
}

#[tokio::test]
async fn test_streaming_working_update_user_role_mapping() {
    let remote = Remote::default();
    let mut working = doing("task-u", "ctx-u", WORKING, "User echo");
    working.status.message.as_mut().unwrap().role = Role::User;
    remote.add(working);
    remote.add(done("task-u", &[("art-u", "Done")]));
    let updates = updates_of(&remote).await;
    assert_eq!(texts(&updates), ["User echo", "Done"]);
    // Python takes the role of the other agent. Here it never speaks as the user, see `docs/differences.md`.
    assert_eq!(updates[0].role, Some(OwnRole::ASSISTANT));
}

#[tokio::test]
async fn test_background_with_status_message_yields_continuation_token() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(doing("task-bg", "ctx-bg", WORKING, "Should be ignored"));
    let (updates, _) = streamed(&agent, background("Hello")).await;
    assert_eq!(updates.len(), 1);
    let token = token_json(updates[0].continuation_token.as_ref());
    assert_eq!(token["task_id"], "task-bg");
    assert_eq!(updates[0].contents.len(), 0);
}

#[tokio::test]
async fn test_non_streaming_does_not_surface_intermediate_messages() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(doing("task-ns", "ctx-ns", WORKING, "Intermediate"));
    remote.add(done("task-ns", &[("art-ns", "Final")]));
    let answer = whole(&agent, follow("task-ns")).await;
    assert_eq!(answer.messages.len(), 1);
    assert_eq!(answer.messages[0].text(), "Final");
}

#[tokio::test]
async fn test_terminal_no_artifacts_after_working_with_content() {
    let remote = Remote::default();
    remote.add(doing("task-t", "ctx-t", WORKING, "Working on it..."));
    remote.add(task("task-t", "ctx-t", TaskState::Completed));
    let updates = updates_of(&remote).await;
    assert_eq!(texts(&updates), ["Working on it...", ""]);
    assert_eq!(updates[1].contents.len(), 0);
}

#[tokio::test]
async fn test_streaming_working_update_with_empty_parts_is_skipped() {
    let remote = Remote::default();
    let mut working = task("task-ep", "ctx-ep", WORKING);
    working.status.message = Some(says_parts("empty", Vec::new()));
    remote.add(working);
    remote.add(done("task-ep", &[("art-ep", "Result")]));
    assert_eq!(texts(&updates_of(&remote).await), ["Result"]);
}

#[tokio::test]
async fn test_streaming_status_update_event_yields_content() {
    let remote = Remote::default();
    let end = says("msg-status-done", "Done");
    let event = changed("task-status", TaskState::Completed, Some(end));
    remote.add(event.clone());
    let updates = updates_of(&remote).await;
    assert_eq!(texts(&updates), ["Done"]);
    assert_eq!(updates[0].role, Some(OwnRole::ASSISTANT));
    assert_eq!(updates[0].message_id.as_deref(), Some("msg-status-done"));
    assert_eq!(updates[0].raw.get(), Some(&event));
}

#[tokio::test]
async fn test_streaming_working_status_gates_content() {
    let remote = Remote::default();
    remote.add(changed(
        "task-status",
        WORKING,
        Some(says("m", "Processing...")),
    ));
    assert_eq!(updates_of(&remote).await.len(), 0);
}

#[tokio::test]
async fn test_non_streaming_terminal_status_update_surfaces_content() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    let text = "Done! Here is your answer.";
    remote.add(changed(
        "task-ts",
        TaskState::Completed,
        Some(says("m", text)),
    ));
    let answer = whole(&agent, follow("task-ts")).await;
    assert_eq!(answer.messages.len(), 1);
    assert_eq!(answer.messages[0].text(), text);
}

#[tokio::test]
async fn test_non_streaming_working_content_gated() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    let text = "Here is your answer from working state.";
    remote.add(changed("task-acc", WORKING, Some(says("m", text))));
    remote.add(changed("task-acc", TaskState::Completed, None));
    let answer = whole(&agent, follow("task-acc")).await;
    assert_eq!(answer.messages.len(), 0);
}

#[tokio::test]
async fn test_non_streaming_intermediate_discarded_when_terminal_has_content() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(changed(
        "task-wi",
        WORKING,
        Some(says("m", "Still thinking...")),
    ));
    let end = Some(says("msg-final", "Final answer"));
    remote.add(changed("task-wi", TaskState::Completed, end));
    let answer = whole(&agent, follow("task-wi")).await;
    assert_eq!(answer.messages.len(), 1);
    assert_eq!(answer.messages[0].text(), "Final answer");
    // A run with one question gets one item.
    remote.add(done("task-one", &[("art", "One")]));
    assert_eq!(agent.run("Hello").await.unwrap().text(), "One");
}
