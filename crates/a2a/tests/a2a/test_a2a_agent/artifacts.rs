//! Results that come in parts.

use agent_framework_a2a::protocol::*;
use agent_framework_core::RunRequest;
use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, MergeMode, Message as OwnMessage, OperationState,
};

use crate::remote::*;

fn texts(updates: &[AgentResponseUpdate]) -> Vec<String> {
    updates.iter().map(AgentResponseUpdate::text).collect()
}

/// "Hello " and "world", then the whole task.
fn hello_world(remote: &Remote, task_id: &str) {
    remote.add(chunk(task_id, "artifact", Part::text("Hello "), false));
    remote.add(chunk(task_id, "artifact", Part::text("world"), true));
    let mut task = done(task_id, &[("artifact", "Hello world")]);
    task.context_id = "ctx".to_owned();
    remote.add(task);
}

#[tokio::test]
async fn test_streaming_artifact_update_event_yields_content() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    let event = chunk("task-art", "artifact-1", Part::text("Hello"), false);
    remote.add(event.clone());
    let (updates, _) = streamed(&agent, RunRequest::new("Hello")).await;
    assert_eq!(texts(&updates), ["Hello"]);
    assert_eq!(updates[0].message_id.as_deref(), Some("artifact-1"));
    assert_eq!(updates[0].raw.get(), Some(&event));
}

#[tokio::test]
async fn test_streaming_artifact_replacement_discards_previous_heterogeneous_snapshot() {
    let address = Part::url("https://example.com/replacement").with_media_type("text/plain");
    let bytes = Part::raw(b"replacement".to_vec()).with_media_type("application/octet-stream");
    for (part, kind) in [(address, "uri"), (bytes, "data")] {
        let remote = Remote::default();
        let agent = remote.agent().await;
        remote.add(chunk(
            "task",
            "artifact-replace",
            Part::text("stale"),
            false,
        ));
        remote.add(chunk("task", "artifact-replace", part, false));
        let (updates, answer) = streamed(&agent, RunRequest::new("Hello")).await;
        let modes: Vec<_> = updates.iter().map(|update| update.merge_mode).collect();
        assert_eq!(modes, [Some(MergeMode::Replace); 2]);
        assert_eq!(answer.messages.len(), 1);
        let contents = &answer.messages[0].contents;
        assert_eq!(contents.len(), 1);
        assert_eq!(contents[0].type_name(), kind);
    }
}

#[tokio::test]
async fn test_streaming_artifact_update_event_does_not_duplicate_terminal_task_artifacts() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    hello_world(&remote, "task-art-dup");
    let (updates, answer) = streamed(&agent, RunRequest::new("Hello")).await;
    assert_eq!(updates[0].contents[0].merge_mode, Some(MergeMode::Replace));
    assert_eq!(updates[1].contents[0].merge_mode, Some(MergeMode::Append));
    assert_eq!(texts(&updates), ["Hello ", "world"]);
    assert_eq!(answer.text(), "Hello world");
    assert_eq!(answer.messages.len(), 1);
}

#[tokio::test]
async fn test_streaming_background_artifacts_emit_terminal_marker_without_duplication() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(task("task-art-background", "ctx", TaskState::Working));
    hello_world(&remote, "task-art-background");
    let (updates, answer) = streamed(&agent, background("Hello")).await;
    assert_eq!(updates.len(), 4);
    assert_eq!(updates[0].contents.len(), 0);
    assert!(updates[0].continuation_token.is_some());
    assert_eq!(texts(&updates[1..3]), ["Hello ", "world"]);
    let so_far = AgentResponse::from_updates(updates[..3].iter().cloned()).unwrap();
    assert!(so_far.continuation_token.is_some());
    assert_eq!(updates[3].contents.len(), 0);
    assert_eq!(updates[3].continuation_token, None);
    assert_eq!(updates[3].operation_state, Some(OperationState::Terminal));
    assert_eq!(answer.text(), "Hello world");
    assert_eq!(answer.continuation_token, None);
}

#[tokio::test]
async fn test_streaming_terminal_task_artifacts_are_emitted_when_terminal_event_has_no_content() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(done(
        "task-art-final",
        &[("artifact-final", "Final artifact")],
    ));
    let (updates, _) = streamed(&agent, RunRequest::new("Hello")).await;
    assert_eq!(texts(&updates), ["Final artifact"]);
    assert_eq!(updates[0].message_id.as_deref(), Some("artifact-final"));
}

#[tokio::test]
async fn test_streaming_terminal_task_only_emits_unstreamed_artifacts() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(chunk(
        "task",
        "artifact-streamed",
        Part::text("Hello"),
        false,
    ));
    let artifacts = [
        ("artifact-streamed", "Hello"),
        ("artifact-final", "Goodbye"),
    ];
    remote.add(done("task", &artifacts));
    let (updates, answer) = streamed(&agent, RunRequest::new("Hello")).await;
    assert_eq!(texts(&updates), ["Hello", "Goodbye"]);
    let messages: Vec<_> = answer.messages.iter().map(OwnMessage::text).collect();
    assert_eq!(messages, ["Hello", "Goodbye"]);
}

#[tokio::test]
async fn test_non_streaming_artifact_update_surfaces_content() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    let text = "Artifact content";
    remote.add(chunk("task-anu", "art-ns", Part::text(text), false));
    // The same artifact again.
    remote.add(done("task-anu", &[("art-ns", text)]));
    let answer = whole(&agent, follow("task-anu")).await;
    assert_eq!(answer.messages.len(), 1);
    assert_eq!(answer.messages[0].text(), text);
}
