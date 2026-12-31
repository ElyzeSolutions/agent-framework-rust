//! `AgentFrameworkResponseHandlerWorkflowTests.cs`: agents one after the other behind the host.

use std::sync::Arc;

use agent_framework_testkit::ActingAgent;
use agent_framework_workflows::{AgentExecutor, Executor, WorkflowBuilder};

use crate::support::flows::{Flows, flow, texts};
use crate::support::{input_of, says};

fn step(id: &str, agent: &ActingAgent) -> Executor {
    let step = AgentExecutor::new(Arc::new(agent.clone())).id(id);
    step.build().unwrap()
}

#[tokio::test]
async fn sequential_workflow_single_agent_produces_text_output_async() {
    let echo = says("Hello from the workflow!");
    let flows = Flows::new(move || flow(&step("echo", &echo)));
    for is_stream in [false, true] {
        let more = serde_json::json!({"stream": is_stream});
        let reply = flows.caller().send("Hello", more).await;
        assert_eq!(texts(&reply.complete()), ["Hello from the workflow!"]);
    }
}

#[tokio::test]
async fn sequential_workflow_two_agents_produces_output_from_both_async() {
    let first = says("First agent says hello");
    let second = says("Second agent says goodbye");
    let last = second.clone();
    let flows = Flows::new(move || {
        let (first, second) = (step("agent1", &first), step("agent2", &last));
        let build = WorkflowBuilder::new(&first).output_from([&first, &second]);
        build.edge(&first, &second).build().unwrap()
    });
    let reply = flows.caller().say("Process this").await;
    assert_eq!(
        texts(&reply.complete()),
        ["First agent says hello", "Second agent says goodbye"]
    );
    let heard = serde_json::json!(input_of(&second, 0)).to_string();
    assert!(heard.contains("First agent says hello"), "{heard}");
}
