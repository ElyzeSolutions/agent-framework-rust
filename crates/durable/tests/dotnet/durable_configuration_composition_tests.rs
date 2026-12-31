//! Agents and workflows on one worker, in each order.

use std::sync::Arc;

use agent_framework_durable::{DurableAgent, DurableWorkflow, Tasks};
use agent_framework_workflows::{SubWorkflow, Workflow, WorkflowBuilder};

use crate::bench::{agent, asker, model, node, pass, single};

fn add_agent(tasks: &mut Tasks, name: &str) {
    let agent = DurableAgent::new(agent(name, &model(&["hi"]))).unwrap();
    agent.register(tasks).unwrap();
}

fn add_workflow(tasks: &mut Tasks, workflow: &Workflow) {
    let workflow = workflow.clone();
    let workflow = DurableWorkflow::new(move || Ok(workflow.clone())).unwrap();
    workflow.register(tasks).unwrap();
}

/// The names of the entities and of the runs.
fn names(tasks: &Tasks) -> (Vec<String>, Vec<String>) {
    let names = tasks.names();
    let runs = names.orchestrations.into_iter().map(|task| task.name);
    let (mut entities, mut runs) = (names.entities, runs.collect::<Vec<_>>());
    entities.sort();
    runs.sort();
    (entities, runs)
}

/// The names after both orders. They must be the same.
fn both(agents: &[&str], workflow: &Workflow) -> (Vec<String>, Vec<String>) {
    let [first, second] = [true, false].map(|is_first| {
        let mut tasks = Tasks::new();
        if is_first {
            add_workflow(&mut tasks, workflow);
        }
        for name in agents {
            add_agent(&mut tasks, name);
        }
        if !is_first {
            add_workflow(&mut tasks, workflow);
        }
        names(&Arc::new(tasks))
    });
    assert_eq!(first, second);
    first
}

fn owned(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

#[test]
fn configure_durable_agents_then_workflows_registers_both_agent_and_workflow() {
    let mut tasks = Tasks::new();
    add_agent(&mut tasks, "Assistant");
    add_workflow(&mut tasks, &single("Translate", &pass("start")));
    let wanted = (owned(&["dafx-assistant"]), owned(&["dafx-Translate"]));
    assert_eq!(names(&tasks), wanted);
}

#[test]
fn configure_durable_workflows_then_agents_registers_both_agent_and_workflow() {
    let wanted = (owned(&["dafx-assistant"]), owned(&["dafx-Translate"]));
    let workflow = single("Translate", &pass("start"));
    assert_eq!(both(&["Assistant"], &workflow), wanted);
}

/// An agent of a workflow has an entity of its own there. So the same agent can also stand alone.
#[test]
fn configure_durable_workflows_then_agents_promotes_workflow_registered_agent_instead_of_throwing()
{
    let workflow = single("Promoted", &node("Assistant", &model(&["hi"])));
    let entities = owned(&["dafx-assistant", "dafx-promoted-assistant"]);
    let wanted = (entities, owned(&["dafx-Promoted"]));
    assert_eq!(both(&["Assistant"], &workflow), wanted);
}

#[test]
fn configure_durable_options_allows_request_port_and_subworkflow_alias_sharing_name_with_agent() {
    let (start, port) = (pass("start"), asker("ApprovalAgent", "ask"));
    let child = single("Child", &pass("child-start"));
    let alias = SubWorkflow::new("SubworkflowAgent", &child).build();
    let alias = alias.unwrap();
    let build = WorkflowBuilder::new(&start).name("Parent");
    let build = build.edge(&start, &port).edge(&start, &alias);
    let parent = build.build().unwrap();
    let entities = owned(&["dafx-approvalagent", "dafx-subworkflowagent"]);
    let wanted = (entities, owned(&["dafx-Child", "dafx-Parent"]));
    assert_eq!(
        both(&["ApprovalAgent", "SubworkflowAgent"], &parent),
        wanted
    );
}
