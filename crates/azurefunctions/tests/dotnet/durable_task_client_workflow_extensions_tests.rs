//! A function of the program starts a workflow of the app without HTTP.

use std::sync::Arc;

use serde_json::json;

use crate::host::{Echo, app};
use crate::stage::{Stage, echoing, stage};

#[tokio::test]
async fn as_workflow_client_starts_registered_workflow_by_name_async() {
    let host = stage(echoing("TestWorkflow"));
    let client = host
        .app
        .workflow_client("TestWorkflow", Arc::new(host.clone()));

    client.unwrap().start_as("run-1", "hello").await.unwrap();

    let [start] = &*host.log().started else {
        panic!("one start");
    };
    assert_eq!(
        (start.name.as_str(), start.id.as_str()),
        ("dafx-TestWorkflow", "run-1")
    );
    let input = json!({"_durable_workflow_version": 2, "input": "hello"});
    assert_eq!(start.input, Some(input));
}

fn check_unknown(host: &Stage, name: &str) {
    let error = host.app.workflow_client(name, Arc::new(host.clone()));
    let error = error.unwrap_err().to_string();
    assert!(error.contains("The app has no such workflow."), "{error}");
    assert_eq!(host.log().started.len(), 0);
}

#[test]
fn as_workflow_client_throws_when_workflow_not_registered_async() {
    check_unknown(&stage(echoing("TestWorkflow")), "UnknownWorkflow");
}

#[test]
fn as_workflow_client_in_agent_only_app_throws_workflow_not_registered_async() {
    let host = Stage::new(app([Echo::named("TestAgent")]));
    check_unknown(&host, "TestWorkflow");
}
