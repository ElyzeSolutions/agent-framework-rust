//! `DelegatingAIAgentTests`: an agent around another agent that changes nothing.

use std::sync::Arc;

use agent_framework_agent::ProvidedAgent;
use agent_framework_core::types::AgentResponseUpdate;
use agent_framework_core::{Agent as _, AgentExt as _, Session};
use agent_framework_testkit::{AgentReply, ScriptedAgent, in_time};
use futures_util::StreamExt as _;

/// An agent, and one around it.
fn agents() -> (Arc<ScriptedAgent>, ProvidedAgent) {
    let parts = ["Message 1", "Message 2"].map(AgentResponseUpdate::text_part);
    let reply = AgentReply::Updates(parts.into());
    let inner = ScriptedAgent::described("test-agent", Some("Test Description"), move |_, _| {
        reply.clone()
    });
    let outer = ProvidedAgent::new(Arc::<ScriptedAgent>::clone(&inner), Vec::new()).unwrap();
    (inner, outer)
}

#[test]
fn id_delegates_to_inner_agent() {
    assert_eq!(&*agents().1.info().id, "test-agent-id");
}

#[test]
fn name_delegates_to_inner_agent() {
    assert_eq!(agents().1.info().name.as_deref(), Some("test-agent"));
}

#[test]
fn description_delegates_to_inner_agent() {
    let (_, outer) = agents();
    let description = outer.info().description.as_deref();
    assert_eq!(description, Some("Test Description"));
}

/// The inner agent got the message and the session of the caller, one time.
fn assert_passed_on(inner: &ScriptedAgent, session: &Session) {
    assert_eq!(inner.inputs(), [["Test message"]]);
    let request = inner.requests().remove(0);
    assert_eq!(request.session.unwrap().id(), session.id());
}

#[tokio::test]
async fn run_async_defaults_to_inner_agent_async() {
    let (inner, outer) = agents();
    let session = Session::new();
    let run = outer.run("Test message").session(&session);
    let response = in_time(run).await.unwrap();
    assert_eq!(response.text(), "Message 1Message 2");
    assert_passed_on(&inner, &session);
}

#[tokio::test]
async fn run_streaming_async_defaults_to_inner_agent_async() {
    let (inner, outer) = agents();
    let session = Session::new();
    let mut stream = outer.run("Test message").session(&session).stream();
    let mut texts = Vec::new();
    while let Some(update) = in_time(stream.next()).await {
        texts.push(update.unwrap().text());
    }
    assert_eq!(texts, ["Message 1", "Message 2"]);
    assert_passed_on(&inner, &session);
}
