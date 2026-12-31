use agent_framework_core::types::ErrorKind;
use agent_framework_core::{AgentExt, Session};
use agent_framework_testkit::in_time;

use crate::fake::{FakeClaude, Script, turn};

/// A program that answers this number of prompts in one conversation.
fn program(turns: usize) -> FakeClaude {
    let turns = (0..turns).map(|_| turn("Hello!", "provider-conversation-1"));
    FakeClaude::default().then(Script::new(turns))
}

/// Another session with the same conversation of Claude Code.
fn restored(service_id: &str) -> Session {
    let session = Session::new();
    session.set_service_id(Some(service_id.into()));
    session
}

#[test]
fn test_create_session() {
    assert_eq!(Session::new().service_id(), None);
}

#[test]
fn test_create_session_with_service_session_id() {
    let session = Session::with_id("existing-session-123");
    assert_eq!(session.id(), "existing-session-123");
    assert_eq!(session.service_id(), None);
}

#[tokio::test]
async fn test_acquire_client_creates_fresh_owned_client() {
    let fake = program(1);
    in_time(fake.agent().run("hello").session(&Session::new()))
        .await
        .unwrap();
    assert_eq!(fake.commands().len(), 1);
    assert!(
        !fake.commands()[0]
            .arguments
            .iter()
            .any(|argument| argument.starts_with("--resume"))
    );
}

#[tokio::test]
async fn test_acquire_client_forwards_resume_id() {
    let fake = program(1);
    in_time(
        fake.agent()
            .run("hello")
            .session(&restored("provider-session-1")),
    )
    .await
    .unwrap();
    let arguments = &fake.commands()[0].arguments;
    assert!(arguments.contains(&"--resume=provider-session-1".to_owned()));
}

#[tokio::test]
async fn test_acquire_client_reuses_injected_client_for_same_session() {
    let fake = program(2);
    let agent = fake.builder().client(fake.client()).build().unwrap();
    let session = Session::new();
    in_time(agent.run("one").session(&session)).await.unwrap();
    in_time(agent.run("two").session(&session)).await.unwrap();
    assert_eq!(fake.commands().len(), 1);
    assert_eq!(fake.prompts(), ["one", "two"]);
    assert_eq!(fake.living(), 1);
}

#[tokio::test]
async fn test_injected_client_rejects_second_session() {
    let fake = program(2);
    let agent = fake.builder().client(fake.client()).build().unwrap();
    in_time(agent.run("one").session(&Session::new()))
        .await
        .unwrap();
    let error = in_time(agent.run("two").session(&Session::new()))
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AgentInvalidRequest);
    assert!(error.to_string().contains("single Claude conversation"));
    assert_eq!(fake.prompts(), ["one"]);
}

#[tokio::test]
async fn test_injected_client_allows_reconstructed_same_conversation() {
    let fake = program(2);
    let agent = fake.builder().client(fake.client()).build().unwrap();
    let first = Session::new();
    in_time(agent.run("one").session(&first)).await.unwrap();
    let restored = restored("provider-conversation-1");
    assert_ne!(restored.id(), first.id());
    in_time(agent.run("two").session(&restored)).await.unwrap();
    assert_eq!(fake.commands().len(), 1);
}

#[tokio::test]
async fn test_injected_client_rejects_different_conversation() {
    let fake = program(2);
    let agent = fake.builder().client(fake.client()).build().unwrap();
    in_time(agent.run("one").session(&Session::new()))
        .await
        .unwrap();
    let other = restored("provider-conversation-2");
    let error = in_time(agent.run("two").session(&other)).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AgentInvalidRequest);
    assert!(error.to_string().contains("single Claude conversation"));
}

#[tokio::test]
async fn test_injected_client_reused_across_runs_without_session() {
    let (fake, own) = (program(2), FakeClaude::default());
    let agent = own.builder().client(fake.client()).build().unwrap();
    in_time(agent.run("first")).await.unwrap();
    in_time(agent.run("second")).await.unwrap();
    assert_eq!(own.commands().len(), 0);
    assert_eq!(fake.commands().len(), 1);
    assert_eq!((fake.living(), fake.asked_to_end()), (1, 0));
}

#[tokio::test]
async fn test_two_fresh_sessions_use_separate_clients() {
    let fake = program(1).then(Script::new([turn("Hello!", "provider-conversation-2")]));
    let agent = fake.agent();
    in_time(agent.run("hello").session(&Session::new()))
        .await
        .unwrap();
    in_time(agent.run("hello").session(&Session::new()))
        .await
        .unwrap();
    assert_eq!(fake.commands().len(), 2);
    assert_eq!(fake.living(), 0);
}

#[tokio::test]
async fn test_owned_client_disconnected_after_run() {
    let fake = program(1);
    in_time(fake.agent().run("hello")).await.unwrap();
    // It got the time to end by itself.
    assert_eq!((fake.living(), fake.asked_to_end()), (0, 0));
}
