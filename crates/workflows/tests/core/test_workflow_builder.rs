use std::sync::Arc;

use agent_framework_workflows::{
    AgentExecutorResponse, Condition, Context, EdgeGroupKind, Executor, Switch, Workflow,
    WorkflowBuilder,
};

use crate::agents::FakeAgent;
use crate::helpers::{MockMessage, build_problem, ids};

fn mock_executor(id: &str) -> Executor {
    let handler = |_: MockMessage, _: Context<MockMessage, MockMessage>| async { Ok(()) };
    Executor::function(id, handler).unwrap()
}

fn mock_aggregator(id: &str) -> Executor {
    let handler = |_: Vec<MockMessage>, _: Context<MockMessage>| async { Ok(()) };
    Executor::function(id, handler).unwrap()
}

#[test]
fn test_workflow_builder_fluent_api() {
    let [start, split, left, right, end] =
        ["start", "split", "left", "right", "end"].map(mock_executor);
    let join = mock_aggregator("join");
    let workflow = WorkflowBuilder::new(&start)
        .max_iterations(5)
        .edge(&start, &split)
        .fan_out(&split, [&left, &right])
        .fan_in([&left, &right], &join)
        .chain([&join, &end])
        .build()
        .unwrap();
    let groups = workflow.graph().groups();
    let internal = |group: &&_| {
        matches!(
            agent_framework_workflows::EdgeGroup::kind(group),
            EdgeGroupKind::Internal
        )
    };
    assert_eq!(groups.iter().filter(internal).count(), 6);
    assert_eq!(groups.len(), 4 + 6);
    assert_eq!(workflow.start_id(), "start");
    assert_eq!(workflow.graph().executors().len(), 6);
    assert_eq!(workflow.max_iterations(), 5);
}

#[test]
fn test_fan_out_edges_with_direct_instances() {
    let [source, one, two] = ["Source", "Target1", "Target2"].map(mock_executor);
    let build = WorkflowBuilder::new(&source).fan_out(&source, [&one, &two]);
    let workflow = build.build().unwrap();
    for id in ["Source", "Target1", "Target2"] {
        assert!(workflow.graph().executor(id).is_some());
    }
}

#[test]
fn test_fan_in_edges_with_direct_instances() {
    let [one, two] = ["Source1", "Source2"].map(mock_executor);
    let build = WorkflowBuilder::new(&one)
        .edge(&one, &two)
        .fan_in([&one, &two], mock_aggregator("Aggregator"));
    let workflow = build.build().unwrap();
    for id in ["Source1", "Source2", "Aggregator"] {
        assert!(workflow.graph().executor(id).is_some());
    }
}

#[test]
fn test_chain_with_direct_instances() {
    let steps = ["Step1", "Step2", "Step3"].map(mock_executor);
    let workflow = WorkflowBuilder::new(&steps[0])
        .chain(&steps)
        .build()
        .unwrap();
    for step in &steps {
        assert!(workflow.graph().executor(step.id()).is_some());
    }
    assert_eq!(workflow.start_id(), "Step1");
}

#[test]
fn test_add_edge_with_condition() {
    let (source, target) = (mock_executor("Source"), mock_executor("Target"));
    let positive = Condition::new("positive", |message: &MockMessage| {
        message.data.as_i64() > Some(0)
    });
    let build = WorkflowBuilder::new(&source).edge_when(&source, &target, positive);
    let workflow = build.build().unwrap();
    assert!(workflow.graph().executor("Source").is_some());
    assert!(workflow.graph().executor("Target").is_some());
}

#[test]
fn test_with_output_from_with_executor_instances() {
    let (a, b) = (mock_executor("executor_a"), mock_executor("executor_b"));
    let build = WorkflowBuilder::new(&a).output_from([&b]).edge(&a, &b);
    let workflow = build.build().unwrap();
    assert_eq!(ids(workflow.output_executors()), ["executor_b"]);
}

#[test]
fn test_with_output_from_with_executor_instances_by_id() {
    let (a, b) = (mock_executor("ExecutorA"), mock_executor("ExecutorB"));
    // Another executor value with the same id names the same node.
    let build = WorkflowBuilder::new(&a)
        .output_from([b.clone()])
        .edge(&a, &b);
    let workflow = build.build().unwrap();
    assert_eq!(ids(workflow.output_executors()), ["ExecutorB"]);
}

#[test]
fn test_with_output_from_with_multiple_executors() {
    let [a, b, c] = ["executor_a", "executor_b", "executor_c"].map(mock_executor);
    let workflow = WorkflowBuilder::new(&a)
        .output_from([&a, &c])
        .edge(&a, &b)
        .edge(&b, &c)
        .build()
        .unwrap();
    assert_eq!(
        ids(workflow.output_executors()),
        ["executor_a", "executor_c"]
    );
}

#[test]
fn test_with_output_from_can_be_set_to_different_value() {
    let (a, b) = (mock_executor("executor_a"), mock_executor("executor_b"));
    // The last call wins.
    let build = WorkflowBuilder::new(&a).output_from([&a]).output_from([&b]);
    let workflow = build.edge(&a, &b).build().unwrap();
    assert_eq!(ids(workflow.output_executors()), ["executor_b"]);
}

#[test]
fn test_with_output_from_in_constructor() {
    let [a, b, c] = ["executor_a", "executor_b", "executor_c"].map(mock_executor);
    let build = WorkflowBuilder::new(&a).output_from([&c]);
    let workflow = build.edge(&a, &b).edge(&b, &c).build().unwrap();
    assert_eq!(ids(workflow.output_executors()), ["executor_c"]);
}

#[test]
fn test_with_output_from_with_invalid_executor_raises_validation_error() {
    let build = WorkflowBuilder::new(mock_executor("executor_a"))
        .output_from([mock_executor("executor_b")]);
    let (_, text) = build_problem(build.build());
    assert!(text.contains("Output executor 'executor_b' is not present in the workflow graph"));
}

fn agent(id: &str, name: &str) -> Arc<FakeAgent> {
    FakeAgent::saying(id, name, "")
}

fn agents(workflow: &Workflow) -> Vec<&str> {
    let executors = workflow.graph().executors().iter();
    let agents = executors.filter(|one| one.agent().is_some());
    agents.map(Executor::id).collect()
}

#[test]
fn test_builder_accepts_agents_directly() {
    let (writer, reviewer) = (agent("agent1", "writer"), agent("agent2", "reviewer"));
    let build = WorkflowBuilder::new(&writer).edge(&writer, &reviewer);
    let workflow = build.build().unwrap();
    assert_eq!(workflow.graph().start_id(), "writer");
    assert_eq!(agents(&workflow), ["writer", "reviewer"]);
}

#[test]
fn test_add_agent_reuses_same_wrapper() {
    let (reuse, other) = (agent("agent_reuse", "reuse_agent"), agent("a", "agent_a"));
    let build = WorkflowBuilder::new(&reuse).edge(&reuse, &other);
    let workflow = build.edge(&other, &reuse).build().unwrap();
    assert_eq!(workflow.graph().start_id(), "reuse_agent");
    assert_eq!(agents(&workflow), ["reuse_agent", "agent_a"]);
}

#[test]
fn test_add_agent_duplicate_id_raises_error() {
    let (one, two) = (agent("agent1", "first"), agent("agent2", "first"));
    let error = WorkflowBuilder::new(&one).edge(&one, &two).build();
    let error = error.unwrap_err().to_string();
    assert!(error.contains("Duplicate executor ID"), "{error}");
}

#[test]
fn test_switch_case_with_agents() {
    let router = agent("router_agent", "router");
    let switch = Switch::new()
        .case(
            Condition::new("always", |_: &AgentExecutorResponse| true),
            &agent("h", "handler"),
        )
        .otherwise(&agent("f", "fallback"));
    let workflow = WorkflowBuilder::new(&router).switch(&router, switch);
    let workflow = workflow.build().unwrap();
    assert_eq!(agents(&workflow), ["router", "handler", "fallback"]);
}

#[test]
fn test_with_output_from_with_agent_instances() {
    let (one, two) = (agent("agent_a", "writer"), agent("agent_b", "reviewer"));
    let build = WorkflowBuilder::new(&one).output_from([&two]);
    let workflow = build.edge(&one, &two).build().unwrap();
    assert_eq!(ids(workflow.output_executors()), ["reviewer"]);
}

#[test]
fn test_with_output_from_with_agent_instances_resolves_name() {
    let (one, two) = (agent("agent1", "writer"), agent("agent2", "reviewer"));
    let build = WorkflowBuilder::new(&one).output_from([&two]);
    let workflow = build.edge(&one, &two).build().unwrap();
    assert_eq!(ids(workflow.output_executors()), ["reviewer"]);
}
