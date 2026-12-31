use serde_json::{Value, json};

use crate::stage::{Notes, echo, single, stage};

/// A start of a program that did not know this form yet.
#[tokio::test]
async fn test_workflow_orchestrator_rejects_legacy_recorded_start_before_actions() {
    let notes = Notes::default();
    let kept = notes.clone();
    let host = stage(move || single("input_boundary", &echo("start", &kept)));
    let old = json!({"input": "raw-without-version"});

    host.begin("dafx-input_boundary", "root", None, &old).await;

    let failure = host.failure("root");
    assert!(failure.contains("unsupported execution protocol"));
    assert_eq!(host.waiting(), []);
    assert_eq!(notes.all(), [Value::Null; 0]);
}
