//! Questions and answers.

use agent_framework_a2a::A2ASession;
use agent_framework_a2a::protocol::*;
use agent_framework_core::types::{Content, ErrorKind, Message as OwnMessage, Role as OwnRole};
use agent_framework_core::{AgentExt as _, RunRequest};

use crate::remote::*;

#[tokio::test]
async fn test_run_with_message_response() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(says("msg-123", "Hello from agent!"));
    let answer = agent.run("Hello agent").await.unwrap();
    assert_eq!(answer.messages.len(), 1);
    assert_eq!(answer.messages[0].role, OwnRole::ASSISTANT);
    assert_eq!(answer.messages[0].text(), "Hello from agent!");
    assert_eq!(answer.response_id.as_deref(), Some("msg-123"));
    assert_eq!(remote.calls(), ["send"]);
}

#[tokio::test]
async fn test_run_with_empty_data_content() {
    for is_streamed in [false, true] {
        let remote = Remote::default();
        let agent = remote.agent().await;
        remote.add(says("msg-empty", "Received empty file"));
        let input = user(vec![Content::data(b"", "application/octet-stream")]);
        if is_streamed {
            let (updates, _) = streamed(&agent, RunRequest::new(input)).await;
            assert_eq!(updates[0].text(), "Received empty file");
        } else {
            let answer = whole(&agent, RunRequest::new(input)).await;
            assert_eq!(answer.text(), "Received empty file");
        }
        assert_eq!(remote.calls().len(), 1);
        let message = remote.message();
        assert_eq!(message.parts.len(), 1);
        let part = serde_json::to_value(&message.parts[0]).unwrap();
        assert_eq!(part["raw"], "");
        assert_eq!(part["mediaType"], "application/octet-stream");
    }
}

#[tokio::test]
async fn test_run_with_task_response_single_artifact() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(done("task-456", &[("art-1", "Generated report content")]));
    let answer = agent.run("Generate a report").await.unwrap();
    assert_eq!(answer.messages.len(), 1);
    assert_eq!(answer.messages[0].role, OwnRole::ASSISTANT);
    assert_eq!(answer.messages[0].text(), "Generated report content");
    assert_eq!(answer.response_id.as_deref(), Some("task-456"));
    assert_eq!(remote.calls().len(), 1);
}

#[tokio::test]
async fn test_run_with_task_response_multiple_artifacts() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    let texts = [
        "First artifact content",
        "Second artifact content",
        "Third artifact content",
    ];
    let artifacts = [
        ("art-1", texts[0]),
        ("art-2", texts[1]),
        ("art-3", texts[2]),
    ];
    remote.add(done("task-789", &artifacts));
    let answer = agent.run("Generate multiple outputs").await.unwrap();
    let found: Vec<_> = answer.messages.iter().map(OwnMessage::text).collect();
    assert_eq!(found, texts);
    assert!(
        answer
            .messages
            .iter()
            .all(|one| one.role == OwnRole::ASSISTANT)
    );
    assert_eq!(answer.response_id.as_deref(), Some("task-789"));
}

#[tokio::test]
async fn test_run_with_task_response_no_artifacts() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(done("task-empty", &[]));
    let answer = agent.run("Do something with no output").await.unwrap();
    assert_eq!(answer.response_id.as_deref(), Some("task-empty"));
}

#[tokio::test]
async fn test_run_streaming_with_message_response() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(says("msg-stream-123", "Streaming response from agent!"));
    let (updates, _) = streamed(&agent, RunRequest::new("Hello agent")).await;
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].role, Some(OwnRole::ASSISTANT));
    assert_eq!(updates[0].contents.len(), 1);
    let text = updates[0].contents[0].as_text();
    assert_eq!(text, Some("Streaming response from agent!"));
    assert_eq!(updates[0].response_id.as_deref(), Some("msg-stream-123"));
    assert_eq!(updates[0].message_id.as_deref(), Some("msg-stream-123"));
    assert_eq!(remote.calls(), ["stream"]);
}

#[tokio::test]
async fn test_non_streaming_run_uses_non_streaming_client() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(done("task-ns", &[("art-1", "Non-streaming result")]));
    let answer = agent.run("Hello").await.unwrap();
    assert_eq!(remote.calls(), ["send"]);
    assert_eq!(answer.messages[0].text(), "Non-streaming result");
    assert_eq!(remote.request().configuration, None);
}

#[tokio::test]
async fn test_streaming_run_uses_streaming_client() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(done("task-s", &[("art-1", "Streaming result")]));
    let (updates, _) = streamed(&agent, RunRequest::new("Hello")).await;
    assert_eq!(remote.calls(), ["stream"]);
    assert_eq!(updates[0].contents[0].as_text(), Some("Streaming result"));
}

#[tokio::test]
async fn test_run_raises_when_no_messages_and_no_continuation_token() {
    let agent = Remote::default().agent().await;
    let refusals = [
        agent.run(()).await.unwrap_err(),
        agent.run(Vec::<String>::new()).await.unwrap_err(),
    ];
    for error in refusals {
        assert_eq!(error.kind(), ErrorKind::AgentInvalidRequest);
        let text =
            "A2A agent 'Test Agent' requires a real message or an explicit continuation token.";
        assert_eq!(error.message(), text);
    }
}

#[tokio::test]
async fn test_empty_input_error_includes_session_task_context_without_resuming() {
    let remote = Remote::default();
    let agent = remote
        .builder()
        .name("Remote specialist")
        .build()
        .await
        .unwrap();
    let state = A2ASession {
        context_id: Some("customer-42".to_owned()),
        task_id: Some("task-17".to_owned()),
        task_state: Some(TaskState::Completed),
    };
    let error = agent
        .run(())
        .session(&state.to_session())
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AgentInvalidRequest);
    assert_eq!(
        error.message(),
        "A2A agent 'Remote specialist' requires a real message or an explicit continuation token. \
         Session context: context_id='customer-42', task_id='task-17', task_state=TASK_STATE_COMPLETED."
    );
    assert_eq!(remote.calls().len(), 0);
}

#[tokio::test]
async fn test_run_with_continuation_token_does_not_require_messages() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(task("task-cont", "ctx-cont", TaskState::Completed));
    whole(&agent, follow("task-cont")).await;
    assert_eq!(remote.calls(), ["subscribe"]);
}
