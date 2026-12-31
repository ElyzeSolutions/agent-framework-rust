//! `AgentHostingServiceCollectionExtensionsTests.cs`

use std::sync::Arc;

use agent_framework_hosting::{AgentState, Agents};
use agent_framework_testkit::ScriptedAgent;

fn named(name: &str) -> AgentState {
    AgentState::from_factory(name, || std::future::ready(Ok(ScriptedAgent::saying("ok"))))
}

#[test]
fn add_chat_client_agent_multiple_calls_registers_multiple_agents() {
    let agents = Agents::new().with(named("agent2")).unwrap();
    assert_eq!(agents.only().unwrap().name(), "agent2");
    let agents = agents.with(named("agent1")).unwrap();
    let agents = agents.with(named("agent3")).unwrap();

    let names: Vec<_> = agents.names().collect();
    assert_eq!(names, ["agent1", "agent2", "agent3"]);
    assert_eq!(agents.get("agent3").unwrap().name(), "agent3");
    assert!(agents.get("agent4").is_none());
    assert!(agents.only().is_none());
    // The second agent with a name would take the place of the first one.
    assert!(agents.with(named("agent1")).is_err());
}

#[test]
fn add_chat_client_agent_empty_name_throws_argument_exception() {
    assert!(Agents::new().with(named("")).is_err());
}

#[test]
fn add_ai_agent_empty_name_throws_argument_exception() {
    let agent = ScriptedAgent::saying("ok").with_info(|info| info.name = Some(" ".into()));
    assert!(Agents::new().with(AgentState::new(agent)).is_err());
}

#[test]
fn add_chat_client_agent_valid_special_characters_in_name_succeeds() {
    for name in [
        "agent_name",
        "Agent123",
        "_agent",
        "agent-name",
        "agent.name",
        "agent:type",
        "my.agent_1:type-name",
    ] {
        let agents = Agents::new().with(named(name)).unwrap();
        assert!(agents.get(name).is_some());
    }
}

#[tokio::test]
async fn add_ai_agent_on_host_builder_resolves_within_each_scope() {
    let state = AgentState::from_factory_each_time("scoped-agent", || {
        std::future::ready(Ok(ScriptedAgent::saying("ok")))
    });

    // A run takes its agent once and uses it until its end.
    let first = state.agent().await.unwrap();
    let second = state.agent().await.unwrap();

    assert!(!Arc::ptr_eq(&first, &second));
    assert_eq!(state.name(), "scoped-agent");
}
