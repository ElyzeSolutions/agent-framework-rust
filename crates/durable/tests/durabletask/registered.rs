//! Workflows on a worker, and the names that they get there.

use std::sync::Arc;

use agent_framework_core::Agent;
use agent_framework_durable::{DurableAgent, DurableWorkflow, Tasks};
use agent_framework_workflows::{AgentExecutor, Executor, SubWorkflow, Workflow, WorkflowBuilder};

use crate::bench::{pass, single};
use crate::host::Plain;

pub fn agent(name: &str) -> Arc<dyn Agent> {
    Arc::new(Plain::say("hi").named(name))
}

/// An agent as a step of a workflow. The step has its own id.
pub fn node(id: &str, name: &str) -> Executor {
    AgentExecutor::new(agent(name)).id(id).build().unwrap()
}

/// A workflow with one agent.
pub fn workflow(name: &str, step: &str) -> Workflow {
    single(name, &node(step, "Assistant"))
}

/// A workflow with a step `router` and these workflows inside.
pub fn outer(name: &str, inner: &[(&str, Workflow)]) -> Workflow {
    let router = pass("router");
    let subs = inner.iter();
    let subs = subs.map(|(id, inner)| SubWorkflow::new(*id, inner).build().unwrap());
    let subs: Vec<Executor> = subs.collect();
    let build = WorkflowBuilder::new(&router).name(name);
    let build = (subs.iter()).fold(build, |build, sub| build.edge(&router, sub));
    build.build().unwrap()
}

/// Gives a workflow to the worker. The error is its text.
pub fn configure(tasks: &mut Tasks, workflow: &Workflow) -> Result<(), String> {
    configure_with(tasks, workflow, |agent| agent)
}

/// The same, with other settings for its agents.
pub fn configure_with(
    tasks: &mut Tasks,
    workflow: &Workflow,
    adapt: impl Fn(DurableAgent) -> DurableAgent + Send + Sync + 'static,
) -> Result<(), String> {
    let workflow = workflow.clone();
    let workflow = DurableWorkflow::new(move || Ok(workflow.clone())).unwrap();
    let result = workflow.with_agents(adapt).register(tasks);
    result.map_err(|error| error.message().to_owned())
}

/// The names of the workflows on the worker.
pub fn runs(tasks: &Tasks) -> Vec<String> {
    let names = tasks.names().orchestrations.into_iter();
    let mut names: Vec<String> = names.map(|task| task.name).collect();
    names.sort();
    names
}

pub fn steps(tasks: &Tasks) -> Vec<String> {
    let names = tasks.names().activities.into_iter();
    let mut names: Vec<String> = names.map(|task| task.name).collect();
    names.sort();
    names
}
