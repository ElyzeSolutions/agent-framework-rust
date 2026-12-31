//! An agent with a log says the same about its keys as the agent below it.

use agent_framework_core::{Agent, AgentInfo, AgentStream, RunRequest};
use agent_framework_telemetry::LoggedAgent;

use super::small_agent::SmallAgent;

struct WithKeys(SmallAgent);

impl Agent for WithKeys {
    fn info(&self) -> &AgentInfo {
        self.0.info()
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        self.0.respond(request)
    }

    fn approval_keys(&self) -> Vec<String> {
        vec!["approval".to_owned()]
    }

    fn provider_keys(&self) -> Vec<String> {
        vec!["provider".to_owned()]
    }

    fn history_keys(&self) -> Vec<String> {
        vec!["history".to_owned()]
    }
}

#[test]
fn a_host_finds_the_keys_of_the_agent_below() {
    let agent = LoggedAgent::new(WithKeys(SmallAgent::new()));
    assert_eq!(agent.approval_keys(), ["approval"]);
    assert_eq!(agent.provider_keys(), ["provider"]);
    assert_eq!(agent.history_keys(), ["history"]);
}
