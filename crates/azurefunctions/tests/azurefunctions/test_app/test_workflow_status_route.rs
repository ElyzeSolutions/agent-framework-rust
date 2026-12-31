use agent_framework_durable::backend::{RunFailure, RunPhase};
use serde_json::{Value, json};

use crate::stage::{Stage, echoing, json_of, stage, state, status};

const NAME: &str = "test_workflow";
const RUN: &str = "instance-1";

fn host() -> Stage {
    stage(echoing(NAME))
}

async fn read(host: &Stage) -> Value {
    let (code, body) = json_of(&host.status(NAME, &status(NAME, RUN)).await);
    assert_eq!(code, 200);
    body
}

#[tokio::test]
async fn test_failed_workflow_reports_the_failure_message_without_the_stack() {
    let host = host();
    let mut failed = state(RUN, "dafx-test_workflow", RunPhase::Failed);
    failed.failure = Some(RunFailure {
        kind: "a private type".into(),
        message: "Something went wrong".into(),
    });
    host.show([failed]);

    let body = read(&host).await;

    assert_eq!(body["runtimeStatus"], "Failed");
    assert_eq!(body["error"], "Something went wrong");
    assert_eq!(body["output"], Value::Null);
    assert!(!body.to_string().contains("private"), "{body}");
}

#[tokio::test]
async fn test_timestamps_keep_their_utc_offset() {
    let host = host();
    host.show([state(RUN, "dafx-test_workflow", RunPhase::Completed)]);

    let body = read(&host).await;

    assert_eq!(body["createdTime"], "2026-01-01T00:00:00+00:00");
    assert_eq!(body["lastUpdatedTime"], "2026-01-01T00:00:00+00:00");
}

/// The reason of somebody who ended the run is no list of outputs.
#[tokio::test]
async fn test_non_json_output_is_returned_as_the_original_string() {
    let host = host();
    let mut ended = state(RUN, "dafx-test_workflow", RunPhase::Terminated);
    ended.output = Some(json!("stopped by operator"));
    host.show([ended]);

    let body = read(&host).await;

    assert_eq!(body["runtimeStatus"], "Terminated");
    assert_eq!(body["output"], "stopped by operator");
}
