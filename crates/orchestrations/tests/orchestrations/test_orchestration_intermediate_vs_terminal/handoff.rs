//! The agent that has the conversation speaks.

use agent_framework_orchestrations::HandoffBuilder;

use crate::helpers::ids;
use crate::test_handoff::mock;

/// Two agents, and the first one starts.
pub fn two() -> HandoffBuilder {
    let agents = [mock("alpha", None), mock("beta", None)];
    HandoffBuilder::new(&agents).start_agent("alpha")
}

#[test]
fn test_handoff_builder_designates_every_participant_as_output() {
    let workflow = two().build().unwrap();
    assert_eq!(ids(workflow.output_executors()), ["alpha", "beta"]);
}

#[test]
fn test_handoff_builder_output_from_can_select_workflow_output_participants() {
    let workflow = two().output_from(["alpha"]).build().unwrap();
    assert_eq!(ids(workflow.output_executors()), ["alpha"]);
}

#[test]
fn test_handoff_builder_intermediate_output_from_demotes_from_default_output() {
    let workflow = two().intermediate_from(["alpha"]).build().unwrap();
    assert_eq!(ids(workflow.output_executors()), ["beta"]);
    assert_eq!(ids(workflow.intermediate_executors()), ["alpha"]);
}
