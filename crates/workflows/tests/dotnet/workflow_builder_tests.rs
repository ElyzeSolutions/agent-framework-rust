//! .NET: `WorkflowBuilderTests.cs`.

use agent_framework_core::telemetry::FreshProcess;
use agent_framework_workflows::{
    Condition, DataValue, EdgeGroup, EdgeGroupKind, Executor, Selection, WorkflowBuilder,
};
use serde_json::json;

use super::helpers::forward;

#[test]
fn test_validation_add_edges_out_of_order_does_not_impact_reachability() {
    let [start, middle, end] = ["start", "not-unreachable", "also-not-unreachable"].map(forward);
    let build = WorkflowBuilder::new(&start)
        .edge(&middle, &end)
        .edge(&start, &middle);
    let workflow = build.build().unwrap();
    assert_eq!(workflow.start_id(), "start");
    let mut ids: Vec<&str> = workflow
        .graph()
        .executors()
        .iter()
        .map(Executor::id)
        .collect();
    ids.sort_unstable();
    assert_eq!(ids, ["also-not-unreachable", "not-unreachable", "start"]);
}

/// The one group that starts at `start`.
fn group(build: WorkflowBuilder) -> EdgeGroup {
    let workflow = build.build().unwrap();
    let from_start = |group: &&EdgeGroup| group.source_ids() == ["start"];
    let groups: Vec<&EdgeGroup> = workflow
        .graph()
        .groups()
        .iter()
        .filter(from_start)
        .collect();
    let [group] = groups[..] else {
        panic!("one group: {groups:?}")
    };
    group.clone()
}

/// What the condition says about a text, the same text as plain JSON, a number and `null`.
async fn answers(condition: Condition) -> [bool; 4] {
    let values = [
        DataValue::new("message".to_owned()),
        DataValue::json(json!("message")),
        DataValue::new(42),
        DataValue::json(json!(null)),
    ];
    let mut answers = [false; 4];
    for (answer, value) in answers.iter_mut().zip(&values) {
        *answer = condition.is_true(value).await.unwrap();
    }
    answers
}

async fn single(condition: Condition, wanted: [bool; 4]) {
    let start = forward("start");
    let build = WorkflowBuilder::new(&start).edge_when(&start, forward("target"), condition);
    let group = group(build);
    assert!(matches!(group.kind(), EdgeGroupKind::Single));
    assert_eq!(group.target_ids(), ["target"]);
    let condition = group.edges()[0].condition().unwrap();
    assert_eq!(answers(condition.clone()).await, wanted);
}

#[tokio::test]
async fn forward_message_with_single_target_creates_direct_edge() {
    single(Condition::takes::<String>(), [true, true, false, false]).await;
}

#[tokio::test]
async fn forward_except_with_single_target_creates_direct_edge() {
    single(Condition::refuses::<String>(), [false, false, true, true]).await;
}

/// The targets for each value.
async fn chosen(condition: Condition, values: &[DataValue]) -> Vec<usize> {
    let start = forward("start");
    let build = WorkflowBuilder::new(&start).fan_out_select(
        &start,
        [forward("target1"), forward("target2")],
        Selection::all_when(condition),
    );
    let group = group(build);
    let EdgeGroupKind::FanOut(Some(selection)) = group.kind() else {
        panic!("a fan-out with a selection: {group:?}");
    };
    let targets = ["target1".to_owned(), "target2".to_owned()];
    assert_eq!(group.target_ids(), targets);
    let mut counts = Vec::new();
    for value in values {
        let chosen = selection.choose(value, &targets).await.unwrap();
        assert!(chosen.is_empty() || chosen == targets);
        counts.push(chosen.len());
    }
    counts
}

#[tokio::test]
async fn forward_message_with_multiple_targets_creates_fan_out_edge() {
    let is_match = Condition::new("is match", |text: &String| text == "match");
    let values = [
        DataValue::new("match".to_owned()),
        DataValue::json(json!("match")),
        DataValue::json(json!("other")),
        DataValue::new("other".to_owned()),
        DataValue::new(42),
    ];
    assert_eq!(chosen(is_match, &values).await, [2, 2, 0, 0, 0]);
}

#[tokio::test]
async fn forward_except_with_multiple_targets_creates_fan_out_edge() {
    let values = [
        DataValue::new(42),
        DataValue::json(json!(42)),
        DataValue::json(json!("message")),
        DataValue::new("message".to_owned()),
    ];
    let except = Condition::refuses::<String>();
    assert_eq!(chosen(except, &values).await, [2, 2, 0, 0]);
}

/// In .NET this is the class `WorkflowFeatureUsageTests` of the same file.
mod workflow_feature_usage_tests {
    use super::*;

    #[test]
    fn build_when_validation_fails_does_not_mark_core_workflow() {
        let process = FreshProcess::start();
        let [start, alone] = ["start", "alone"].map(forward);
        // Nothing leads to the second executor.
        let build = WorkflowBuilder::new(&start).edge(&alone, &alone);
        assert!(build.build().is_err());
        assert_eq!(process.token(), None);
        WorkflowBuilder::new(&start).build().unwrap();
        assert!(process.token().is_some());
    }
}
