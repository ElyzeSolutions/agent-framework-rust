//! The id of the executor of an agent.

use agent_framework_workflows::AgentExecutor;

use crate::agents::FakeAgent;

/// The id that an executor gets without one of the author.
fn resolved(id: &str, name: &str) -> String {
    let agent = FakeAgent::saying(id, name, "");
    let executor = AgentExecutor::new(agent).build().unwrap();
    executor.id().to_owned()
}

#[test]
fn test_resolve_agent_id_with_name() {
    assert_eq!(resolved("agent-123", "MyAgent"), "MyAgent");
}

#[test]
fn test_resolve_agent_id_without_name() {
    assert_eq!(resolved("agent-456", ""), "agent-456");
}

#[test]
fn test_resolve_agent_id_with_empty_name() {
    use agent_framework_core::{Agent, AgentInfo, AgentStream, RunRequest};

    struct Nameless(AgentInfo);

    impl Agent for Nameless {
        fn info(&self) -> &AgentInfo {
            &self.0
        }

        fn respond(&self, _: RunRequest) -> AgentStream {
            AgentStream::from_response(agent_framework_core::types::AgentResponse::default())
        }
    }

    let info = AgentInfo {
        id: "agent-789".into(),
        name: Some("".into()),
        description: None,
    };
    let executor = AgentExecutor::new(std::sync::Arc::new(Nameless(info)));
    assert_eq!(executor.build().unwrap().id(), "agent-789");
}

#[test]
fn test_resolve_agent_id_prefers_name_over_id() {
    assert_eq!(resolved("agent-abc", "PreferredName"), "PreferredName");
}
