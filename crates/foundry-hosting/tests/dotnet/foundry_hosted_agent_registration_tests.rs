//! `FoundryHostedAgentRegistrationTests.cs`: one server hosts one agent, with all of its protocols.

use std::sync::Arc;

use agent_framework_core::types::{ErrorKind, Result};
use agent_framework_core::{Agent, AgentInfo, AgentStream, RunRequest};
use agent_framework_foundry_hosting::{
    AgentSource, FoundryServer, HostConfig, Protocol, WorkflowSource,
};

use crate::flows::counting;

/// What the service sends in a request of each protocol. Two protocols never have the same type.
struct RequestA;
struct RequestB;

struct Named(AgentInfo);

impl Agent for Named {
    fn info(&self) -> &AgentInfo {
        &self.0
    }

    fn respond(&self, _: RunRequest) -> AgentStream {
        unreachable!("no test runs the agent")
    }
}

fn agent(id: &str) -> Arc<dyn Agent> {
    let info = AgentInfo {
        id: id.into(),
        ..AgentInfo::default()
    };
    Arc::new(Named(info))
}

fn made<R: Send + Sync + 'static>(id: &str) -> AgentSource<R> {
    let id = id.to_owned();
    AgentSource::from_factory(move |_| {
        let id = id.clone();
        async move {
            Ok(Named(AgentInfo {
                id: id.into(),
                ..AgentInfo::default()
            }))
        }
    })
}

fn built<R: Send + Sync + 'static>() -> WorkflowSource<R> {
    WorkflowSource::new(|_| async { Ok(counting()) })
}

/// A protocol without routes.
struct Of<R>(&'static str, AgentSource<R>);

impl<R: Send + Sync + 'static> Protocol for Of<R> {
    fn install(self, server: FoundryServer) -> Result<FoundryServer> {
        server.serve_agent(self.0, &self.1)
    }
}

fn both(first: AgentSource<RequestA>, second: AgentSource<RequestB>) -> Result<FoundryServer> {
    let server = FoundryServer::from(HostConfig::default()).with(Of("ProtocolA", first))?;
    server.with(Of("ProtocolB", second))
}

fn assert_refused(served: Result<FoundryServer>) {
    let error = served.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    let text = error.message();
    assert!(text.contains("exactly one agent"), "{text}");
    // The text says who is in the way.
    assert!(
        text.contains("ProtocolA") && text.contains("ProtocolB"),
        "{text}"
    );
}

#[test]
fn register_hosted_agent_same_instance_from_another_protocol_reuses_the_first_registration() {
    let agent = agent("concierge");
    let sources = (
        AgentSource::new(Arc::clone(&agent)).unwrap(),
        AgentSource::new(agent).unwrap(),
    );
    assert!(both(sources.0, sources.1).is_ok());
}

/// Rust cannot see that two functions make the same agent, because each protocol gives its function another type. The program says it.
#[test]
fn register_hosted_agent_same_factory_and_lifetime_from_another_protocol_reuses_the_first_registration()
 {
    let (first, second) = (made("one"), made("one"));
    assert!(both(first.with_id("concierge"), second.with_id("concierge")).is_ok());
    let server = FoundryServer::from(HostConfig::default());
    let server = server.serve_workflow("ProtocolA", &built::<RequestA>().with_id("orders"));
    let server = server.unwrap();
    assert!(
        server
            .serve_workflow("ProtocolB", &built::<RequestB>().with_id("orders"))
            .is_ok()
    );
}

#[test]
fn register_hosted_agent_different_instance_throws_and_keeps_the_first_registration() {
    let (first, second) = (agent("concierge"), agent("researcher"));
    assert_refused(both(
        AgentSource::new(first).unwrap(),
        AgentSource::new(second).unwrap(),
    ));
    // Two agents without an id can be two different ones.
    assert_refused(both(
        AgentSource::new(agent("")).unwrap(),
        AgentSource::new(agent("")).unwrap(),
    ));
    let server = FoundryServer::from(HostConfig::default());
    let server = server.serve_workflow("ProtocolA", &built::<RequestA>().with_id("orders"));
    let served = server.unwrap();
    assert_refused(served.serve_workflow("ProtocolB", &built::<RequestB>().with_id("bills")));
}

#[test]
fn register_hosted_agent_different_factory_throws() {
    assert_refused(both(made("concierge"), made("concierge")));
    assert_refused(both(made("one").with_id("a"), made("one").with_id("b")));
}

#[test]
fn register_hosted_agent_instance_and_factory_throws() {
    let ready = agent("concierge");
    assert_refused(both(
        AgentSource::new(Arc::clone(&ready)).unwrap(),
        made("concierge"),
    ));
    assert_refused(both(made("concierge"), AgentSource::new(ready).unwrap()));
}
