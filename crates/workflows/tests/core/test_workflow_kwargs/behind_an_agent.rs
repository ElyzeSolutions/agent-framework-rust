//! Values and tools of a run of the workflow as an agent.

use agent_framework_core::AgentExt as _;
use agent_framework_testkit::tool;
use agent_framework_workflows::{RunValues, WorkflowAgent};
use serde_json::{Value, json};

use super::{capturing, chain, given, shared};
use crate::helpers::soon;
use crate::test_workflow_agent::agent;

/// Runs with these values.
async fn run(agent: &WorkflowAgent, values: RunValues, is_live: bool) {
    let run = agent.run("test message").value(values);
    let end = if is_live {
        soon(run.stream().finish()).await
    } else {
        soon(run.into_future()).await
    };
    end.unwrap();
}

/// One agent gets exactly these values.
async fn reaches(values: Value, is_live: bool) {
    let inner = capturing("inner_agent");
    let workflow = chain(&[&inner]);
    run(&agent(&workflow), shared(values.clone()), is_live).await;
    assert_eq!(given(&inner), values);
}

#[tokio::test]
async fn test_workflow_as_agent_run_propagates_kwargs_to_underlying_agent() {
    let values = json!({"endpoint": "https://api.example.com", "version": "v1"});
    reaches(values, false).await;
}

#[tokio::test]
async fn test_workflow_as_agent_run_stream_propagates_kwargs_to_underlying_agent() {
    reaches(json!({"session_id": "xyz123"}), true).await;
}

#[tokio::test]
async fn test_workflow_as_agent_kwargs_with_complex_nested_data() {
    let level2 = json!({"level3": ["a", "b", "c"], "number": 42});
    let list = json!([1, 2, {"nested": true}]);
    reaches(json!({"level1": {"level2": level2, "list": list}}), false).await;
}

#[tokio::test]
async fn test_workflow_as_agent_propagates_kwargs_to_multiple_agents() {
    let (one, two) = (capturing("agent1"), capturing("agent2"));
    let values = json!({"batch_id": "batch-001"});
    let workflow = chain(&[&one, &two]);
    run(&agent(&workflow), shared(values.clone()), false).await;
    assert_eq!([given(&one), given(&two)], [values.clone(), values]);
}

#[tokio::test]
async fn test_workflow_as_agent_run_normalizes_tools_for_underlying_agent() {
    let inner = capturing("inner_agent");
    let agent = agent(&chain(&[&inner]));
    let client_tool = tool("client_tool", &[], |_| "client result".into());
    let run = agent.run("test message").tool(client_tool);
    soon(run.into_future()).await.unwrap();
    let requests = inner.requests();
    let tools: Vec<_> = requests[0]
        .options
        .tools
        .iter()
        .map(agent_framework_core::Tool::name)
        .collect();
    assert_eq!(tools, ["client_tool"]);
}
