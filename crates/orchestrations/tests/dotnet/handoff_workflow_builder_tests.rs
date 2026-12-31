//! `HandoffWorkflowBuilderTests.cs`

use agent_framework_testkit::FakeClient;
use agent_framework_workflows::Executor;

use crate::handoff::team;

#[test]
fn test_handoff_workflow_builder_explicit_designations_replace_defaults() {
    let client = FakeClient::default();
    let builder = team([("coordinator", &client), ("specialist", &client)]);
    let builder = builder.output_from(["coordinator"]);
    let workflow = builder.intermediate_from(["specialist"]).build().unwrap();
    let ids = |all: Vec<&Executor>| {
        all.iter()
            .map(|one| one.id().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(workflow.output_executors()), ["coordinator"]);
    assert_eq!(ids(workflow.intermediate_executors()), ["specialist"]);
}

#[test]
fn test_handoff_workflow_builder_designation_for_non_participant_throws() {
    let client = FakeClient::default();
    let builder = team([("coordinator", &client), ("specialist", &client)]);
    let error = builder.intermediate_from(["stranger"]).build().unwrap_err();
    assert!(error.message().contains("stranger"));
}
