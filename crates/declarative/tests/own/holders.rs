//! What a workflow from a definition holds: a server asks for it before two people use it.

use std::sync::Arc;

use agent_framework_agent::AgentTool;
use agent_framework_core::{Agent as _, StateId};
use agent_framework_declarative::WorkflowFactory;
use agent_framework_testkit::ActingAgent;
use agent_framework_workflows::Workflow;
use serde_json::{Value, json};

fn workflow(agent: &ActingAgent, action: Value) -> Workflow {
    let tool = AgentTool::new(agent.clone()).name("ask").build().unwrap();
    let factory = WorkflowFactory::new()
        .shared_agent("Brain", Arc::new(agent.clone()))
        .shared_agent("Other", Arc::new(ActingAgent::saying("ok")))
        .tool("ask", tool);
    let definition = json!({"actions": [action]}).to_string();
    factory.workflow_from_yaml(&definition).unwrap()
}

#[test]
fn a_workflow_names_the_memory_of_the_agents_and_tools_that_it_calls() {
    let agent = ActingAgent::saying("ok").remembering();
    let memory: StateId = agent.state_ids().remove(0);
    let call = |name: &str| json!({"kind": "InvokeAzureAgent", "agent": {"name": name}});
    let tool = |name: &str| json!({"kind": "InvokeFunctionTool", "functionName": name});
    for (action, is_held) in [
        (call("Brain"), true),
        (call("Other"), false),
        // Only a run knows the name.
        (call("=Local.Name"), true),
        (tool("ask"), true),
        (tool("=Local.Name"), true),
        (json!({"kind": "EndWorkflow"}), false),
    ] {
        let workflow = workflow(&agent, action.clone());
        assert_eq!(workflow.state_ids().contains(&memory), is_held, "{action}");
    }
}
