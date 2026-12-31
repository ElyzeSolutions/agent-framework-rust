//! The events of the executors of a workflow.

use agent_framework_workflows::{DataValue, WorkflowEvent};
use serde_json::{Value, json};

use super::mapper;
use crate::helpers::{completed, executor_response, failed, invoked};

/// The only event, after the executor began.
fn after_begin(id: &str, event: &WorkflowEvent) -> Value {
    let mut mapper = mapper();
    mapper.workflow(&invoked(id), None);
    let mut events = mapper.workflow(event, None);
    assert_eq!(events.len(), 1);
    events.pop().unwrap()
}

fn with_agent(id: &str) -> Value {
    let answer = DataValue::new(executor_response(id, "Agent response"));
    after_begin(id, &completed(id, vec![answer]))
}

fn is_action(event: &Value, kind: &str, id: &str, status: &str) {
    assert_eq!(event["type"], format!("response.output_item.{kind}"));
    assert_eq!(event["item"]["type"], "executor_action");
    assert_eq!(event["item"]["executor_id"], id);
    assert_eq!(event["item"]["status"], status);
}

#[test]
fn test_executor_invoked_event() {
    let events = mapper().workflow(&invoked("exec_123"), None);
    assert_eq!(events.len(), 1);
    is_action(&events[0], "added", "exec_123", "in_progress");
}

#[test]
fn test_executor_completed_event_simple_data() {
    let data = DataValue::json(json!({ "simple": "result" }));
    let event = after_begin("exec_123", &completed("exec_123", vec![data]));
    is_action(&event, "done", "exec_123", "completed");
    // An executor can send several messages, so the result is always a list.
    assert_eq!(event["item"]["result"], json!([{ "simple": "result" }]));
}

#[test]
fn test_executor_completed_event_with_agent_response() {
    let event = with_agent("exec_agent");
    is_action(&event, "done", "exec_agent", "completed");
    let result = &event["item"]["result"][0];
    assert!(result["agent_response"].is_object(), "{result}");
    assert_eq!(result["full_conversation"].as_array().unwrap().len(), 2);
}

#[test]
fn test_executor_completed_event_serialization_to_json() {
    let text = with_agent("exec_json_test").to_string();
    for part in [
        "executor_action",
        "exec_json_test",
        "completed",
        "Agent response",
    ] {
        assert!(text.contains(part), "{part} is not in {text}");
    }
}

#[test]
fn test_executor_failed_event() {
    let event = after_begin("exec_fail", &failed("exec_fail", "Executor failed"));
    is_action(&event, "done", "exec_fail", "failed");
    // A text, because the screen shows an object only as "[object Object]".
    let error = event["item"]["error"].as_str().unwrap();
    assert!(error.contains("Executor failed"), "{error}");
}

#[test]
fn test_executor_events_carry_created_at_timestamp() {
    let begin = mapper().workflow(&invoked("exec_ts"), None).remove(0);
    let events = [
        begin,
        after_begin("exec_ts", &completed("exec_ts", Vec::new())),
        after_begin("exec_ts", &failed("exec_ts", "no")),
    ];
    for event in events {
        assert!(event["created_at"].as_f64().unwrap() > 0.0, "{event}");
    }
}

#[test]
fn test_executor_completed_maps_to_output_item_done_event() {
    let event = after_begin(
        "exec_output_item",
        &completed("exec_output_item", Vec::new()),
    );
    assert_eq!(event["type"], "response.output_item.done");
}
