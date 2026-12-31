//! One server with several protocols has one agent.

use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_core::{Agent, AgentSetup};
use agent_framework_foundry_hosting::{
    AgentSource, FoundryServer, HostConfig, MemoryStateStores, Protocol, WorkflowSource,
};
use agent_framework_foundry_hosting_a2a::{A2AHost, A2AWorkflowHost};
use agent_framework_foundry_hosting_invocations::InvocationsHost;
use agent_framework_foundry_hosting_responses::{MemoryResponses, ResponsesHost};
use agent_framework_testkit::ActingAgent;
use serde_json::{Value, json};

use crate::support::{Caller, answer, card, text};

struct Both(A2AHost, InvocationsHost);

impl Protocol for Both {
    fn install(self, server: FoundryServer) -> Result<FoundryServer> {
        server.with(self.0)?.with(self.1)
    }
}

fn agent(id: &str, says: &str) -> Arc<dyn Agent> {
    let agent = ActingAgent::streaming(&[says]).with_info(|info| info.id = id.into());
    // The Responses host asks for it.
    Arc::new(agent.with_setup(AgentSetup::default()))
}

/// Both hosts keep their sessions in the same place.
fn both(first: Arc<dyn Agent>, second: Arc<dyn Agent>) -> Both {
    let state = MemoryStateStores::new();
    let a2a = A2AHost::new(AgentSource::new(first).unwrap(), card()).state(Arc::new(state.clone()));
    let invocations =
        InvocationsHost::new(AgentSource::new(second).unwrap()).state(Arc::new(state));
    Both(a2a, invocations)
}

fn responses(agent: Arc<dyn Agent>) -> ResponsesHost {
    ResponsesHost::new(AgentSource::new(agent).unwrap())
        .responses(Arc::new(MemoryResponses::default()))
        .state(Arc::new(MemoryStateStores::new()))
}

struct All(Both, ResponsesHost);

impl Protocol for All {
    fn install(self, server: FoundryServer) -> Result<FoundryServer> {
        server.with(self.0)?.with(self.1)
    }
}

#[tokio::test]
async fn all_protocols_reach_the_same_agent() {
    let agent = agent("concierge", "ok");
    let two = both(Arc::clone(&agent), Arc::clone(&agent));
    let mut caller = Caller::local(All(two, responses(agent)));
    for (path, body, place) in [
        // The Responses host reads the updates, and only the first run of the agent has some.
        (
            "/responses",
            json!({"input": "hello"}),
            "/output/0/content/0/text",
        ),
        ("/invocations", json!({"messages": "hello"}), "/response"),
    ] {
        caller.path = path.to_owned();
        let (status, _, body) = caller.post(body.to_string()).await;
        assert_eq!(status, 200, "{body}");
        let body: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(body.pointer(place), Some(&json!("ok")), "{body}");
    }
    caller.path = "/a2a".to_owned();
    assert_eq!(answer(&caller.send(text("hello")).await), ["ok"]);
}

#[test]
fn a_second_agent_or_a_second_time_is_refused() {
    let server = || FoundryServer::from(HostConfig::default());
    let error = server()
        .with(both(agent("one", ""), agent("two", "")))
        .unwrap_err();
    assert!(error.message().contains("A2A and Invocations"), "{error}");

    let one = both(agent("one", ""), agent("one", ""));
    let error = server()
        .with(All(one, responses(agent("two", ""))))
        .unwrap_err();
    assert!(error.message().contains("A2A and Responses"), "{error}");

    let workflow = WorkflowSource::new(|_| async { unreachable!("no request comes") });
    let state = Arc::new(MemoryStateStores::new());
    let workflow = A2AWorkflowHost::new(workflow, card()).state(state);
    let Both(host, _) = both(agent("one", ""), agent("one", ""));
    let error = server().with(host).unwrap().with(workflow).unwrap_err();
    assert!(error.message().contains("A2A already"), "{error}");
}
