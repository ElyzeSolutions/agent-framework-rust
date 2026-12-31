//! What a host accepts.

use agent_framework_agent::ChatAgent;
use agent_framework_core::ChatOptions;
use agent_framework_foundry_hosting::{AgentSource, FoundryServer};
use agent_framework_foundry_hosting_invocations::InvocationsHost;
use agent_framework_testkit::{FakeClient, ScriptedAgent, say};
use serde_json::json;

use crate::support::local;

pub(super) fn background_agent(is_background: bool) -> (ChatAgent, FakeClient) {
    let client = FakeClient::new([say("unused")]);
    let mut options = ChatOptions::default();
    options
        .extra
        .insert("background".to_owned(), json!(is_background));
    let agent = ChatAgent::builder(client.clone()).options(&options);
    (agent.build().unwrap(), client)
}

#[test]
fn test_accepts_supports_agent_run() {
    let host = InvocationsHost::new(AgentSource::new(ScriptedAgent::saying("hi")).unwrap());
    assert!(FoundryServer::from(local()).with(host).is_ok());
}

#[test]
fn test_rejects_background_enabled_agent_defaults() {
    let (agent, _) = background_agent(true);
    let host = InvocationsHost::new(AgentSource::new(agent).unwrap());
    let error = FoundryServer::from(local()).with(host).unwrap_err();
    let text = "Invocations agent hosting does not support background execution";
    assert!(error.message().starts_with(text));
}

#[test]
fn test_allows_disabled_background_agent_default() {
    let (agent, _) = background_agent(false);
    let host = InvocationsHost::new(AgentSource::new(agent).unwrap());
    assert!(FoundryServer::from(local()).with(host).is_ok());
}
