//! An agent that a program calls through the scheduler.

use agent_framework_core::AgentExt;
use agent_framework_durable::{AgentSessionId, DurableSession};
use agent_framework_testkit::in_time;

use crate::desk::Desk;

fn session(agent: &str) -> DurableSession {
    DurableSession::at(&AgentSessionId::new(agent, "k"))
}

#[tokio::test]
async fn run_async_throws_when_session_belongs_to_different_agent_async() {
    let desk = Desk::new();
    let agent = desk.agent();
    let other = session("reader");
    let error = in_time(agent.run("x").session(&other.session)).await;
    let error = error.unwrap_err().to_string();
    assert!(error.contains("'reader'"), "{error}");
    assert!(error.contains("'writer'"), "{error}");
    // This one is the first that arrives.
    in_time(agent.run("x")).await.unwrap();
    assert_eq!(desk.model.calls(), 1);
}

#[tokio::test]
async fn run_async_allows_session_when_agent_name_matches_async() {
    let desk = Desk::new();
    let session = session("writer");
    let answer = in_time(desk.agent().run("x").session(&session.session)).await;
    assert_eq!(answer.unwrap().text(), "done");
}

#[tokio::test]
async fn run_async_agent_name_comparison_is_case_insensitive_async() {
    let desk = Desk::new();
    let session = session("Writer");
    let answer = in_time(desk.agent().run("x").session(&session.session)).await;
    assert_eq!(answer.unwrap().text(), "done");
}
