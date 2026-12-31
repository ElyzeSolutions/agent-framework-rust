//! What the build of a workflow leaves in the process, and what it checks.

use agent_framework_core::telemetry::{FreshProcess, features};
use agent_framework_declarative::WorkflowFactory;
use agent_framework_testkit::{Logs, Recorder};
use agent_framework_workflows::WorkflowSpan;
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

/// Runs a workflow of one action and gives the names of all spans.
async fn spans(recorder: &Recorder, factory: WorkflowFactory) -> Vec<String> {
    let actions = json!([{"kind": "SendActivity", "id": "say", "activity": "hello"}]);
    let flow = Flow::with(factory, json!({"name": "spans", "actions": actions}));
    let ran = flow.run("test input".to_owned()).await;
    assert_eq!(ran.outputs(), ["hello"]);
    recorder.names()
}

fn has(names: &[String], start: &str) -> bool {
    names.iter().any(|name| name.starts_with(start))
}

#[tokio::test]
async fn build_workflow_with_default_telemetry_applies_telemetry_async() {
    let recorder = Recorder::start();
    let telemetry = recorder.telemetry(&[]).unwrap();
    let names = spans(&recorder, WorkflowFactory::new().telemetry(telemetry)).await;
    for start in ["workflow.build", "invoke_workflow", "edge_group.process"] {
        assert!(has(&names, start), "{start}: {names:?}");
    }
}

#[tokio::test]
async fn build_workflow_with_configure_telemetry_applies_configuration_async() {
    let recorder = Recorder::start();
    let factory = WorkflowFactory::new().telemetry(recorder.telemetry(&[]).unwrap());
    let names = spans(&recorder, factory.hide_span(WorkflowSpan::EdgeGroup)).await;
    assert!(has(&names, "workflow.build") && has(&names, "invoke_workflow"));
    assert!(!has(&names, "edge_group.process"), "{names:?}");
}

#[tokio::test]
async fn build_workflow_without_telemetry_does_not_create_activities_async() {
    let recorder = Recorder::start();
    let off = recorder.telemetry(&[("ENABLE_INSTRUMENTATION", "false")]);
    let names = spans(&recorder, WorkflowFactory::new().telemetry(off.unwrap())).await;
    assert_eq!(names, [""; 0]);
}
