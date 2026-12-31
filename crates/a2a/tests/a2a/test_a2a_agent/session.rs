//! What a session keeps between two runs.

use agent_framework_a2a::protocol::*;
use agent_framework_a2a::{A2AAgent, A2ASession};
use agent_framework_core::{AgentExt as _, Session};
use futures_util::StreamExt as _;
use serde_json::json;

use crate::remote::*;

fn state(context_id: &str, task_id: &str, state: TaskState) -> A2ASession {
    A2ASession {
        context_id: Some(context_id.to_owned()),
        task_id: Some(task_id.to_owned()),
        task_state: Some(state),
    }
}

/// The tasks to which the last message refers.
fn references(remote: &Remote) -> Vec<String> {
    remote.message().reference_task_ids.unwrap_or_default()
}

#[tokio::test]
async fn test_run_passes_session_service_session_id_as_context_id() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(says("msg-ctx", "reply"));
    let session = Session::new();
    session.set_service_id(Some(json!("svc-session-42")));
    agent.run("Hello").session(&session).await.unwrap();
    assert_eq!(
        remote.message().context_id,
        Some("svc-session-42".to_owned())
    );
}

#[tokio::test]
async fn test_run_a2a_session_context_id_used_over_service_session_id() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(says("msg-ctx2", "reply"));
    let session = A2ASession::in_context("a2a-ctx-99").to_session();
    agent.run("Hello").session(&session).await.unwrap();
    assert_eq!(remote.message().context_id, Some("a2a-ctx-99".to_owned()));
}

#[tokio::test]
async fn test_first_message_has_no_reference_task_ids() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(done("task-first", &[("a", "Hello back")]));
    agent.run("Hello").session(&Session::new()).await.unwrap();
    assert_eq!(references(&remote).len(), 0);
}

#[tokio::test]
async fn test_follow_up_message_includes_reference_task_ids() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    let session = Session::new();
    remote.add(done("task-abc-123", &[("a", "First reply")]));
    agent.run("Hello").session(&session).await.unwrap();
    assert_eq!(
        A2ASession::of(&session).task_id,
        Some("task-abc-123".to_owned())
    );
    remote.add(done("task-def-456", &[("a", "Second reply")]));
    agent.run("Follow up").session(&session).await.unwrap();
    assert_eq!(references(&remote), ["task-abc-123"]);
}

#[tokio::test]
async fn test_reference_task_ids_updated_after_each_interaction() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    let session = Session::new();
    for (task_id, before) in [
        ("task-1", None),
        ("task-2", Some("task-1")),
        ("task-3", Some("task-2")),
    ] {
        remote.add(done(task_id, &[("a", "Reply")]));
        agent.run("Message").session(&session).await.unwrap();
        assert_eq!(references(&remote), Vec::from_iter(before));
        assert_eq!(A2ASession::of(&session).task_id, Some(task_id.to_owned()));
    }
}

#[tokio::test]
async fn test_task_id_tracked_from_status_update_events() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    let end = says("msg-status", "Done");
    remote.add(changed("task-from-status", TaskState::Completed, Some(end)));
    let session = Session::new();
    streamed(&agent, within(&session, "Hello")).await;
    let kept = A2ASession::of(&session);
    assert_eq!(kept, state("ctx", "task-from-status", TaskState::Completed));
}

#[tokio::test]
async fn test_no_session_does_not_crash_reference_task_ids() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(done("task-no-session", &[("a", "Reply")]));
    agent.run("Hello").await.unwrap();
    assert_eq!(references(&remote).len(), 0);
}

#[tokio::test]
async fn test_task_id_not_tracked_from_message_payload() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(Message {
        task_id: Some("task-from-message".to_owned()),
        ..says("msg-with-task", "Response")
    });
    let session = Session::new();
    agent.run("Hello").session(&session).await.unwrap();
    assert_eq!(A2ASession::of(&session).task_id, None);
}

#[tokio::test]
async fn test_context_id_assigned_from_response() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(done("task-ctx", &[("a", "Reply")]));
    let session = Session::new();
    agent.run("Hello").session(&session).await.unwrap();
    let kept = json!({"context_id": "test-context", "task_id": "task-ctx", "task_state": 3});
    assert_eq!(session.service_id(), Some(kept));
}

#[tokio::test]
async fn test_context_id_tracked_from_message_payload() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(Message {
        context_id: Some("server-ctx-123".to_owned()),
        ..says("msg-ctx-only", "Hello!")
    });
    let session = Session::new();
    agent.run("Hi").session(&session).await.unwrap();
    let kept = json!({"context_id": "server-ctx-123", "task_id": null, "task_state": null});
    assert_eq!(session.service_id(), Some(kept));
}

#[tokio::test]
async fn test_context_id_mismatch_raises_error() {
    let items: [fn() -> Item; 4] = [
        || {
            let context_id = Some("ctx".to_owned());
            Message {
                context_id,
                ..says("message-1", "Reply")
            }
            .into()
        },
        || done("task-1", &[("artifact-1", "Reply")]).into(),
        || changed("task-1", TaskState::Completed, Some(says("m", "Reply"))).into(),
        || chunk("task-1", "artifact-1", Part::text("Reply"), false).into(),
    ];
    for item in items {
        for is_streamed in [false, true] {
            let remote = Remote::default();
            let agent = remote.agent().await;
            remote.add(item());
            let session = Session::new();
            session.set_service_id(Some(json!("different-context")));
            let mut request = follow("task-1");
            request.session = Some(session.clone());
            let error = if is_streamed {
                let mut stream = start(&agent, request);
                // The first thing that a reader sees is the error.
                stream.next().await.unwrap().unwrap_err()
            } else {
                try_whole(&agent, request).await.unwrap_err()
            };
            let text = "differs from the session's context_id";
            assert!(error.message().contains(text));
            assert_eq!(session.service_id(), Some(json!("different-context")));
        }
    }
}

fn start(
    agent: &A2AAgent,
    request: agent_framework_core::RunRequest,
) -> agent_framework_core::AgentStream {
    agent_framework_core::Agent::respond(agent, request)
}

#[tokio::test]
async fn test_task_state_tracked_on_session() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    let question = "What is your name?";
    remote.add(doing(
        "task-input",
        "ctx-input",
        TaskState::InputRequired,
        question,
    ));
    let session = Session::new();
    agent.run("Start").session(&session).await.unwrap();
    let kept = A2ASession::of(&session);
    assert_eq!(
        kept,
        state("ctx-input", "task-input", TaskState::InputRequired)
    );
}

#[tokio::test]
async fn test_plain_agent_session_tracks_structured_service_session_id() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    let session = Session::new();
    remote.add(done("task-plain", &[("a", "Reply")]));
    agent.run("Hello").session(&session).await.unwrap();
    let kept = A2ASession::of(&session);
    assert_eq!(
        kept,
        state("test-context", "task-plain", TaskState::Completed)
    );
    remote.add(done("task-plain-2", &[("a", "Reply 2")]));
    agent.run("Follow up").session(&session).await.unwrap();
    assert_eq!(references(&remote), ["task-plain"]);
}

#[test]
fn test_a2a_agent_session_serialization() {
    let state = state("ctx-456", "task-789", TaskState::Completed);
    let session = state.to_session();
    let saved = serde_json::to_string(&session).unwrap();
    let restored: Session = serde_json::from_str(&saved).unwrap();
    assert_eq!(restored.id(), session.id());
    assert_eq!(A2ASession::of(&restored), state);
}

#[tokio::test]
async fn test_plain_agent_session_structured_service_session_id_for_input_required() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    let session = state("ctx-ir", "task-ir-123", TaskState::InputRequired).to_session();
    remote.add(doing(
        "task-ir-456",
        "ctx-ir",
        TaskState::Completed,
        "Thanks!",
    ));
    agent
        .run("My name is Alice")
        .session(&session)
        .await
        .unwrap();
    assert_eq!(remote.message().task_id, Some("task-ir-123".to_owned()));
    assert_eq!(references(&remote).len(), 0);
}

#[test]
fn test_a2a_agent_otel_conversation_id_uses_context_id() {
    let session = state("ctx-otel", "task-otel", TaskState::Working).to_session();
    assert_eq!(
        A2AAgent::conversation_id(&session),
        Some("ctx-otel".to_owned())
    );
}

#[tokio::test]
async fn test_input_required_sets_task_id_instead_of_reference() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    let session = Session::new();
    let question = "What is your name?";
    remote.add(doing(
        "task-ir",
        "ctx-ir",
        TaskState::InputRequired,
        question,
    ));
    agent.run("Start").session(&session).await.unwrap();
    let kept = A2ASession::of(&session);
    assert_eq!(kept, state("ctx-ir", "task-ir", TaskState::InputRequired));
    remote.add(doing(
        "task-ir-2",
        "ctx-ir",
        TaskState::Completed,
        "Thanks!",
    ));
    agent
        .run("My name is Alice")
        .session(&session)
        .await
        .unwrap();
    assert_eq!(remote.message().task_id, Some("task-ir".to_owned()));
    assert_eq!(references(&remote).len(), 0);
}
