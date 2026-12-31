//! The host for agents.

mod approvals;
mod consents;
mod own_tools;
mod slow;
mod test_background_defaults;
mod test_busy_sessions;
mod test_handle_invoke;
mod test_init;
mod test_parsed_requests;
mod test_partition_key;
mod test_session_lifecycle;
mod test_streaming_failures_and_compatibility;
mod test_workflow_agent_rejection;

use std::sync::Arc;

use agent_framework_core::types::{AgentResponseUpdate, Result};
use agent_framework_foundry_hosting::{AgentSource, InvalidHostedRequest, ParsedAgentRequest};
use agent_framework_foundry_hosting_invocations::{InvocationRequest, InvocationsHost};
use agent_framework_testkit::{Act, ActingAgent};
use serde_json::Value;

use crate::support::sessions::Sessions;

/// A host for one agent, with its sessions in the memory.
fn host(agent: &ActingAgent, sessions: &Sessions) -> InvocationsHost {
    InvocationsHost::new(AgentSource::new(agent.clone()).unwrap())
        .sessions(Arc::new(sessions.clone()))
}

/// An agent that makes a new agent for each request.
fn factory(agent: &ActingAgent, sessions: &Sessions) -> InvocationsHost {
    let agent = agent.clone();
    let source = AgentSource::from_factory(move |_: Arc<InvocationRequest>| {
        let agent = agent.clone();
        async move { Ok(agent) }
    });
    InvocationsHost::new(source).sessions(Arc::new(sessions.clone()))
}

fn streaming(updates: Vec<AgentResponseUpdate>) -> ActingAgent {
    ActingAgent::new(Act::Stream(updates))
}

/// Reads a body in the form of a test.
fn parse(
    host: InvocationsHost,
    read: impl Fn(&Value) -> Result<ParsedAgentRequest, InvalidHostedRequest> + Send + Sync + 'static,
) -> InvocationsHost {
    let read = Arc::new(read);
    host.parse_input(move |request| {
        let read = Arc::clone(&read);
        async move { Ok(read(&request.json()?)?) }
    })
}
