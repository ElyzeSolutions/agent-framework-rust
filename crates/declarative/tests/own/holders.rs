//! What a workflow from a definition holds: a server asks for it before two people use it.

use agent_framework_agent::AgentTool;
use agent_framework_core::{Agent as _, OwnState as _, OwnerMark, StateId};
use agent_framework_declarative::WorkflowFactory;
use agent_framework_testkit::ActingAgent;
use agent_framework_workflows::Workflow;
use serde_json::{Value, json};

fn workflow(agent: &ActingAgent, action: &Value) -> Workflow {
    let tool = AgentTool::new(agent.clone()).name("ask").build().unwrap();
    let factory = WorkflowFactory::new()
        .agent("Brain", agent.clone())
        .agent("Other", ActingAgent::saying("ok"))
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
        let workflow = workflow(&agent, &action);
        assert_eq!(workflow.state_ids().contains(&memory), is_held, "{action}");
    }
}

/// The next input goes on with the variables of the last one, also without an agent.
#[test]
fn a_workflow_from_a_definition_belongs_to_the_first_one() {
    let end = json!({"kind": "EndWorkflow"});
    let owners = workflow(&ActingAgent::saying("ok"), &end).owners();
    assert!(OwnerMark::claim(&owners, Some("anna")));
    assert!(!OwnerMark::claim(&owners, Some("ben")));
}
