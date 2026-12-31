//! One participant after the other, as a manager plans.

use agent_framework_orchestrations::MagenticBuilder;

use crate::common::echo;
use crate::helpers::ids;
use crate::test_magentic::FakeManager;

fn alone() -> MagenticBuilder {
    MagenticBuilder::new([echo("alpha")]).manager(FakeManager::satisfied)
}

#[test]
fn test_magentic_builder_default_only_manager_designated() {
    let workflow = alone().build().unwrap();
    assert_eq!(ids(workflow.output_executors()), ["magentic_orchestrator"]);
    assert_eq!(ids(workflow.intermediate_executors()), [] as [&str; 0]);
}

#[test]
fn test_magentic_builder_output_from_designates_workflow_output_participants() {
    let workflow = alone().output_from(["alpha"]).build().unwrap();
    let expected = ["alpha", "magentic_orchestrator"];
    assert_eq!(ids(workflow.output_executors()), expected);
}

#[test]
fn test_magentic_builder_intermediate_output_from_designates_intermediate_workers() {
    let workflow = alone().intermediate_from(["alpha"]).build().unwrap();
    assert_eq!(ids(workflow.output_executors()), ["magentic_orchestrator"]);
    assert_eq!(ids(workflow.intermediate_executors()), ["alpha"]);
}
