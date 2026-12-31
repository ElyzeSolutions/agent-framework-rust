//! `ConcurrentWorkflowBuilderTests.cs`

use std::sync::Arc;

use agent_framework_core::types::{AgentResponse, Message};
use agent_framework_core::{Agent, AgentInfo, AgentStream, ResponseStream, RunRequest};
use agent_framework_orchestrations::ConcurrentBuilder;
use tokio::sync::Barrier;

use crate::common::{done, echo};

/// An agent that answers only when all agents run.
struct Meeting(AgentInfo, Arc<Barrier>);

impl Meeting {
    fn agent(name: &str, barrier: &Arc<Barrier>) -> Arc<dyn Agent> {
        let info = AgentInfo {
            id: name.into(),
            name: Some(name.into()),
            description: None,
        };
        Arc::new(Self(info, Arc::clone(barrier)))
    }
}

impl Agent for Meeting {
    fn info(&self) -> &AgentInfo {
        &self.0
    }

    fn respond(&self, _: RunRequest) -> AgentStream {
        let (barrier, name) = (Arc::clone(&self.1), self.0.id.to_string());
        ResponseStream::generate(move |_| async move {
            barrier.wait().await;
            Ok(Message::assistant(name).into())
        })
    }
}

/// Without the same time, the agents would wait for ever.
#[tokio::test]
async fn test_concurrent_workflow_builder_agents_run_in_parallel_async() {
    let barrier = Arc::new(Barrier::new(2));
    let agents = [
        Meeting::agent("agent1", &barrier),
        Meeting::agent("agent2", &barrier),
    ];
    let workflow = ConcurrentBuilder::new(agents).build().unwrap();
    for _ in 0..3 {
        let result = done(workflow.run("abc".to_owned())).await;
        let answer = &result.outputs::<AgentResponse>()[0];
        let texts: Vec<_> = answer.messages.iter().map(Message::text).collect();
        assert_eq!(texts, ["agent1", "agent2"]);
    }
}

#[test]
fn test_concurrent_workflow_builder_with_description_propagates_to_workflow() {
    let builder = ConcurrentBuilder::new([echo("agent1")]);
    let builder = builder.description("describes the concurrent fan-out/fan-in");
    let workflow = builder.build().unwrap();
    let expected = Some("describes the concurrent fan-out/fan-in");
    assert_eq!(workflow.description(), expected);
}
