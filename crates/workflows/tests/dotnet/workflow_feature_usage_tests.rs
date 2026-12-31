//! .NET: the class `WorkflowFeatureUsageTests` in `WorkflowBuilderTests.cs`.

use agent_framework_core::telemetry::FreshProcess;
use agent_framework_workflows::WorkflowBuilder;

use super::helpers::forward;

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
