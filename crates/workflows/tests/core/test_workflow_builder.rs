use agent_framework_workflows::{Condition, Context, EdgeGroupKind, Executor, WorkflowBuilder};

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
