//! The state on the screen while the model writes the arguments.

use agent_framework_ag_ui::PredictState;

use crate::support::*;

async fn write(arguments: &[&str]) -> Value {
    let part = |arguments: &&str| called("update_document", "call-1", *arguments);
    let contents: Vec<_> = arguments.iter().map(part).collect();
    let options = with_fields(&[("document", "string")])
        .predict(PredictState::new("document", "update_document", "content"))
        .confirm(false);
    let messages = &user("Write a document")["messages"];
    let mut input = in_run("thread-predict", "run-predict", messages);
    input["state"] = json!({"document": ""});
    play_stub(&contents, options, &input).await
}

#[tokio::test]
async fn test_predictive_state_emits_deltas_during_tool_args() {
    let events = write(&["", r#"{"content": "Hello"#, r#" world"}"#]).await;
    bookends(&events);
    no_error(&events);
    assert_eq!(len(&custom(&events, "PredictState")), 1);
    has_type(&events, "STATE_DELTA");
}

#[tokio::test]
async fn test_predictive_state_snapshot_after_tool_end() {
    let events = write(&[r#"{"content": "Final text"}"#]).await;
    bookends(&events);
    has_type(&events, "STATE_SNAPSHOT");
    let change = &first(&events, "STATE_DELTA")["delta"][0];
    assert_eq!(change["value"], "Final text");
}

#[tokio::test]
async fn test_predictive_state_ordered_events() {
    let expected = [
        "RUN_STARTED",
        "CUSTOM",
        "STATE_SNAPSHOT",
        "TOOL_CALL_START",
        "TOOL_CALL_ARGS",
        "RUN_FINISHED",
    ];
    in_order(&write(&[r#"{"content": "doc"}"#]).await, &expected);
}
