//! The conversation of the caller.

use agent_framework_agent::SessionHistory;
use agent_framework_core::types::Message;
use agent_framework_core::{AgentExt as _, History, Session};
use agent_framework_testkit::{reloaded, saved_history};
use agent_framework_workflows::{Memory, WorkflowAgent};

use super::super::{agent, capturing, texts, turn};
use crate::agents::{lines, said};
use crate::helpers::soon;

type Seen = Memory<Vec<Message>>;

fn new(is_live: bool) -> (Seen, WorkflowAgent) {
    let seen = Seen::default();
    let agent = agent(&capturing(&seen, is_live));
    (seen, agent)
}

fn seen_texts(seen: &Seen) -> Vec<String> {
    seen.with(|messages| texts(messages))
}

#[tokio::test]
async fn test_session_conversation_history_included_in_workflow_run() {
    let (seen, agent) = new(false);
    turn(&agent, "New user question", &Session::new(), false).await;
    assert_eq!(seen_texts(&seen), ["New user question"]);
}

#[tokio::test]
async fn test_session_conversation_history_included_in_workflow_stream() {
    let (seen, agent) = new(false);
    turn(&agent, "How are you?", &Session::new(), true).await;
    assert_eq!(seen_texts(&seen), ["How are you?"]);
}

#[tokio::test]
async fn test_empty_session_works_correctly() {
    let (seen, agent) = new(false);
    let session = Session::new();
    turn(&agent, "Just a new message", &session, false).await;
    assert_eq!(seen_texts(&seen), ["Just a new message"]);
}

#[tokio::test]
async fn test_workflow_as_agent_adds_default_history_provider() {
    let (seen, agent) = new(false);
    let session = Session::new();
    turn(&agent, "first message", &session, false).await;
    turn(&agent, "second message", &session, false).await;
    assert_eq!(saved_history(&session).len(), 4);
    let texts = seen_texts(&seen);
    assert!(texts.contains(&"first message".to_owned()));
    assert!(texts.contains(&"second message".to_owned()));
}

/// The three messages that the workflow gets in the second turn.
fn second_turn(first: &str, second: &str) -> Vec<(String, String)> {
    said(&[
        ("user", first),
        ("assistant", "Received 1 messages"),
        ("user", second),
    ])
}

#[tokio::test]
async fn test_multi_turn_session_stores_responses() {
    let (seen, agent) = new(false);
    let session = Session::new();
    turn(&agent, "My name is Bob", &session, false).await;
    turn(&agent, "What is my name?", &session, false).await;
    let expected = second_turn("My name is Bob", "What is my name?");
    assert_eq!(seen.with(|messages| lines(messages)), expected);
}

#[tokio::test]
async fn test_multi_turn_session_stores_responses_streaming() {
    let (seen, agent) = new(true);
    let session = Session::new();
    turn(&agent, "Hello", &session, true).await;
    turn(&agent, "Follow up", &session, true).await;
    let expected = second_turn("Hello", "Follow up");
    assert_eq!(seen.with(|messages| lines(messages)), expected);
}

#[tokio::test]
async fn test_multi_turn_session_roundtrip_serialization() {
    let (seen, agent) = new(false);
    let session = Session::new();
    turn(&agent, "My name is Bob", &session, false).await;
    let session = reloaded(&session);
    turn(&agent, "What is my name?", &session, false).await;
    let expected = second_turn("My name is Bob", "What is my name?");
    assert_eq!(seen.with(|messages| lines(messages)), expected);
}

#[tokio::test]
async fn test_no_history_provider_injected_when_session_is_none() {
    let (seen, agent) = new(false);
    for _ in 0..2 {
        soon(agent.run("hello").into_future()).await.unwrap();
        assert_eq!(seen_texts(&seen), ["hello"]);
    }
}

#[tokio::test]
async fn test_no_history_provider_injected_when_session_is_none_streaming() {
    let (seen, agent) = new(true);
    for _ in 0..2 {
        soon(agent.run("hello").stream().finish()).await.unwrap();
        assert_eq!(seen_texts(&seen), ["hello"]);
    }
}

#[tokio::test]
async fn test_no_injection_when_history_provider_with_load_messages_exists() {
    let (_, agent) = new(false);
    let build = agent.workflow().as_agent();
    let own = History::new(SessionHistory::with_id("custom"));
    let agent = build.provider(own).build().unwrap();
    let session = Session::new();
    turn(&agent, "hello", &session, false).await;
    assert!(session.contains("custom"));
    assert!(!session.contains("in_memory"));
}

#[tokio::test]
async fn test_injection_when_history_provider_with_load_messages_false() {
    let (seen, agent) = new(false);
    let build = agent.workflow().as_agent();
    let audit = History::new(SessionHistory::with_id("audit")).write_only();
    let agent = build.provider(audit).build().unwrap();
    let session = Session::new();
    turn(&agent, "hello", &session, false).await;
    assert!(session.contains("audit"));
    assert_eq!(saved_history(&session).len(), 2);
    turn(&agent, "again", &session, false).await;
    assert_eq!(seen_texts(&seen).len(), 3);
}

/// Each message is one time in the session.
async fn three_turns(is_live: bool) {
    let (seen, agent) = new(is_live);
    let session = Session::new();
    for input in ["first", "second", "third"] {
        turn(&agent, input, &session, is_live).await;
    }
    assert_eq!(saved_history(&session).len(), 6);
    assert_eq!(seen_texts(&seen).len(), 5);
}

#[tokio::test]
async fn test_no_duplicate_injection_on_multiple_runs() {
    three_turns(false).await;
}

#[tokio::test]
async fn test_no_duplicate_injection_on_multiple_runs_streaming() {
    three_turns(true).await;
}

#[tokio::test]
async fn test_injection_with_session_in_streaming_mode() {
    let (_, agent) = new(true);
    let session = Session::new();
    turn(&agent, "hello", &session, true).await;
    assert_eq!(saved_history(&session).len(), 2);
}
