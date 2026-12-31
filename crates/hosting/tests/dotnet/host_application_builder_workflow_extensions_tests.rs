//! `HostApplicationBuilderWorkflowExtensionsTests.cs`
//!
//! Rust has no container for services. The program gives a function that builds the workflow, and an agent out of it.

use std::sync::Arc;

use agent_framework_core::AgentExt as _;
use agent_framework_core::types::{Message, Result};
use agent_framework_hosting::{AgentState, Agents, Owner, WorkflowState};
use agent_framework_workflows::{
    CheckpointStorage as _, Context, Executor, InMemoryCheckpointStorage, Workflow, WorkflowBuilder,
};

/// Always says the same.
fn output_workflow(name: &str) -> Result<Workflow> {
    let say = |_: Vec<Message>, ctx: Context<(), Message>| async move {
        ctx.output(Message::assistant("workflow output"));
        Ok(())
    };
    let output = Executor::function("output", say)?;
    WorkflowBuilder::new(&output).name(name).build()
}

fn agent(workflow: &'static str, name: &'static str) -> AgentState {
    AgentState::from_factory_each_time(name, move || {
        std::future::ready(
            output_workflow(workflow).and_then(|flow| flow.as_agent().name(name).build()),
        )
    })
}

#[test]
fn add_workflow_empty_name_throws_argument_exception() {
    let state = WorkflowState::new("", async || output_workflow("flow"));
    assert!(state.key(&Owner::new("ana").unwrap(), "s1").is_err());
}

#[test]
fn add_workflow_valid_special_characters_in_name_succeeds() {
    let owner = Owner::new("ana").unwrap();
    for name in [
        "workflow_name",
        "Workflow123",
        "_workflow",
        "workflow-name",
        "workflow.name",
        "workflow:type",
        "my.workflow_1:type-name",
    ] {
        let state = WorkflowState::new(name, async || output_workflow("flow"));
        assert_eq!(state.name(), name);
        state.key(&owner, "s1").unwrap();
    }
}

#[test]
fn add_as_ai_agent_without_name_uses_workflow_name() {
    let agent = output_workflow("testWorkflow")
        .unwrap()
        .as_agent()
        .build()
        .unwrap();
    let state = AgentState::from_shared(Arc::new(agent));
    assert_eq!(state.name(), "testWorkflow");
}

#[test]
fn add_as_ai_agent_with_name_uses_provided_name() {
    let flow = output_workflow("testWorkflow").unwrap();
    let agent = flow.as_agent().name("testAgent").build().unwrap();
    assert_eq!(AgentState::from_shared(Arc::new(agent)).name(), "testAgent");
    assert_eq!(flow.name(), "testWorkflow");
}

#[tokio::test]
async fn add_as_ai_agent_with_different_name_retrieves_workflow_correctly() {
    let agents = Agents::new().with(agent("myWorkflow", "myAgent")).unwrap();
    assert!(agents.get("myWorkflow").is_none());
    let agent = agents.get("myAgent").unwrap().agent().await.unwrap();
    assert_eq!(agent.info().name.as_deref(), Some("myAgent"));
}

#[tokio::test]
async fn add_as_ai_agent_includes_workflow_output_in_response_async() {
    let agent = agent("outputWorkflow", "outputWorkflow")
        .agent()
        .await
        .unwrap();
    let response = agent.run("hello").await.unwrap();
    assert_eq!(response.text(), "workflow output");
}

#[tokio::test]
async fn add_as_ai_agent_multiple_agents_from_same_workflow() {
    let agents = Agents::new().with(agent("testWorkflow", "agent1")).unwrap();
    let agents = agents.with(agent("testWorkflow", "agent2")).unwrap();
    for name in ["agent1", "agent2"] {
        let agent = agents.get(name).unwrap().agent().await.unwrap();
        assert_eq!(agent.info().name.as_deref(), Some(name));
    }
}

#[test]
fn add_as_ai_agent_with_empty_name_throws_argument_exception() {
    assert!(Agents::new().with(agent("testWorkflow", "")).is_err());
}

#[tokio::test]
async fn add_as_ai_agent_captures_options_at_registration_async() {
    let storage = Arc::new(InMemoryCheckpointStorage::default());
    let agent = output_workflow("workflow").unwrap().as_agent();
    let agent = agent.id("original-id").name("original-name");
    let agent = agent.description("Original description");
    let own = Arc::<InMemoryCheckpointStorage>::clone(&storage);
    let agent = agent.checkpoints(own).build().unwrap();

    let info = agent_framework_core::Agent::info(&agent);
    assert_eq!(&*info.id, "original-id");
    assert_eq!(info.name.as_deref(), Some("original-name"));
    assert_eq!(info.description.as_deref(), Some("Original description"));
    let response = agent.run("hello").await.unwrap();
    assert_eq!(response.text(), "workflow output");
    assert!(!storage.list("workflow").await.unwrap().is_empty());
}
