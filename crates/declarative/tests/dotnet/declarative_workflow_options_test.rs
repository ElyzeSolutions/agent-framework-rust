//! What the build of a workflow leaves in the process, and what it checks.

use agent_framework_core::telemetry::{FreshProcess, features};
use agent_framework_declarative::WorkflowFactory;
use agent_framework_testkit::Logs;
use serde_json::json;

use crate::support::flow::Flow;

#[test]
fn build_workflow_marks_declarative_workflow_after_successful_build() {
    let process = FreshProcess::start();
    Flow::of(json!([{"kind": "EndConversation", "id": "end_all"}]));
    let expected = format!("v1.{:x}", 1_u128 << features::DECLARATIVE_WORKFLOW);
    assert_eq!(process.token(), Some(expected));
}

#[test]
fn build_workflow_when_definition_is_invalid_does_not_mark_declarative_workflow() {
    let process = FreshProcess::start();
    let workflow = WorkflowFactory::new().workflow_from_yaml("kind: Workflow");
    assert!(workflow.is_err());
    assert_eq!(process.token(), None);
}

/// As in Python the build works and the action fails. A warning at the build says so.
#[tokio::test]
async fn build_workflow_when_expression_exceeds_limits_throws() {
    let logs = Logs::start();
    let formula = format!("={}", vec!["1"; 5_001].join("+"));
    let flow = Flow::of(json!([
        {"kind": "SetVariable", "id": "set_result", "variable": "Local.Result", "value": formula},
    ]));
    let warnings = logs.warnings().join("\n");
    assert!(warnings.contains("set_result"), "{warnings}");
    assert!(warnings.len() < 1_000, "{warnings}");
    let error = flow.try_run(json!({})).await.err().unwrap().to_string();
    assert!(
        error.len() < 1_000 && error.contains("more than 10000"),
        "{error}"
    );
}
