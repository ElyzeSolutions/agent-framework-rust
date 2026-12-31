//! `HostApplicationBuilderAgentExtensionsTests.cs`

use agent_framework_core::AgentExt as _;
use agent_framework_hosting::AgentState;
use agent_framework_testkit::ScriptedAgent;

#[tokio::test]
async fn add_chat_client_agent_with_explicit_or_keyed_client_resolves_scoped_agent_async() {
    let state = AgentState::from_factory_each_time("assistant", || {
        let agent = ScriptedAgent::saying("Configured client response");
        std::future::ready(Ok(agent.with_info(|info| {
            info.name = Some("assistant".into());
            info.description = Some("A scoped assistant.".into());
        })))
    });

    let agent = state.agent().await.unwrap();
    let response = agent.run("Hello").await.unwrap();

    assert_eq!(response.text(), "Configured client response");
    assert_eq!(agent.info().name.as_deref(), Some("assistant"));
    let description = agent.info().description.as_deref();
    assert_eq!(description, Some("A scoped assistant."));
}
