//! Making the agent.

use agent_framework_agent::SessionHistory;
use agent_framework_core::types::ErrorKind;
use agent_framework_core::{Agent as _, ContextProvider, History};
use agent_framework_workflows::{Context, Executor, Workflow, WorkflowBuilder};

use super::super::simple;

fn workflow() -> Workflow {
    let start = simple("executor1", "Response", false);
    WorkflowBuilder::new(&start).build().unwrap()
}

#[test]
fn test_workflow_as_agent_method() {
    let workflow = workflow();
    let agent = workflow.as_agent().name("TestAgent").build().unwrap();
    assert_eq!(agent.info().name.as_deref(), Some("TestAgent"));
    assert!(agent.info().id.starts_with("WorkflowAgent_"));
    assert_eq!(agent.workflow().id(), workflow.id());
    let agent = workflow.as_agent().build().unwrap();
    assert_eq!(agent.workflow().id(), workflow.id());
}

#[test]
fn test_workflow_as_agent_with_description_and_context_providers() {
    let build = workflow().as_agent().name("MyAgent");
    let build = build.description("A test agent");
    let history = History::new(SessionHistory::with_id("mine"));
    let agent = build.provider(history).build().unwrap();
    assert_eq!(agent.info().name.as_deref(), Some("MyAgent"));
    assert_eq!(agent.info().description.as_deref(), Some("A test agent"));
    let ids: Vec<_> = agent.providers().iter().map(ContextProvider::id).collect();
    assert_eq!(ids, ["mine"]);
}

#[test]
fn test_workflow_as_agent_defaults_name_and_description_from_workflow() {
    let start = simple("executor1", "Response", false);
    let build = WorkflowBuilder::new(&start).name("my-workflow");
    let workflow = build.description("Workflow description").build().unwrap();
    let agent = workflow.as_agent().build().unwrap();
    assert_eq!(agent.info().name.as_deref(), Some("my-workflow"));
    let description = agent.info().description.as_deref();
    assert_eq!(description, Some("Workflow description"));
}

#[test]
fn test_workflow_as_agent_cannot_handle_agent_inputs() {
    let handler = |_: bool, _: Context| async { Ok(()) };
    let start = Executor::function("test", handler).unwrap();
    let workflow = WorkflowBuilder::new(&start).build().unwrap();
    let error = workflow.as_agent().build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    let text = "Workflow's start executor cannot handle list[Message]";
    assert!(error.message().contains(text));
}

#[test]
fn test_workflow_agent_keeps_explicit_context_providers() {
    let history = History::new(SessionHistory::with_id("custom-memory"));
    let agent = workflow().as_agent().provider(history).build().unwrap();
    let ids: Vec<_> = agent.providers().iter().map(ContextProvider::id).collect();
    assert_eq!(ids, ["custom-memory"]);
}
