mod host;

use agent_framework_ag_ui::{TOOL_RESULT_DISPLAY, TOOL_RESULT_STATE};

use super::super::support::*;

#[test]
fn test_emits_state_snapshot_after_tool_call_result() {
    let tool_return = state_update(
        "Weather: 14°C",
        &json!({"weather": {"temp": 14, "conditions": "foggy"}}),
    );
    let content = function_result("call_1", json!([tool_return]));
    let mut flow = Flow::new();
    flow.open("call_1", "tool");
    let events = flow.emit(&content);
    let event_types = json!(types(&events));
    assert_eq!(event_types[0], "TOOL_CALL_END");
    assert_eq!(event_types[1], "TOOL_CALL_RESULT");
    let state_idx = types(&events)
        .iter()
        .position(|name| name == "STATE_SNAPSHOT")
        .unwrap();
    assert_eq!(state_idx, 2);
    assert_eq!(
        events[state_idx]["snapshot"],
        json!({"weather": {"temp": 14, "conditions": "foggy"}})
    );
}

#[test]
fn test_updates_flow_current_state() {
    let tool_return = state_update("", &json!({"a": 1}));
    let content = function_result("c1", json!([tool_return]));
    let mut flow = Flow::with_state(&json!({"existing": "value"}));
    flow.emit(&content);
    assert_eq!(flow.state(), json!({"existing": "value", "a": 1}));
}

#[test]
fn test_merge_overrides_existing_key() {
    let tool_return = state_update("", &json!({"existing": "new"}));
    let content = function_result("c1", json!([tool_return]));
    let mut flow = Flow::with_state(&json!({"existing": "old", "other": 1}));
    flow.emit(&content);
    assert_eq!(flow.state(), json!({"existing": "new", "other": 1}));
}

#[test]
fn test_no_state_snapshot_when_result_has_no_state() {
    let content = function_result("c1", json!("plain"));
    let mut flow = Flow::new();
    let events = flow.emit(&content);
    assert!(items(&events).all(|e| e["type"] != "STATE_SNAPSHOT"));
}

#[test]
fn test_predictive_handler_without_pending_updates_emits_no_snapshot() {
    let mut flow = Flow::with_state(&json!({"existing": "value"}))
        .predict(&json!({"draft": {"tool": "write_draft", "tool_argument": "body"}}));
    let content = function_result("c1", json!("plain"));
    let events = flow.emit(&content);
    assert!(items(&events).all(|e| e["type"] != "STATE_SNAPSHOT"));
    assert_eq!(flow.state(), json!({"existing": "value"}));
}

#[test]
fn test_predictive_handler_with_pending_updates_emits_snapshot() {
    let mut flow = Flow::with_state(&json!({"existing": "value"}))
        .predict(&json!({"draft": {"tool": "write_draft", "tool_argument": "body"}}));
    let call = json!({"type": "function_call", "call_id": "c1", "name": "write_draft", "arguments": "{\"body\":\"updated\"}"});
    let deltas = of_type(&flow.emit(&call), "STATE_DELTA");
    let content = function_result("c1", json!("plain"));
    let events = flow.emit(&content);
    assert_eq!(len(&deltas), 1);
    let snapshots = of_type(&events, "STATE_SNAPSHOT");
    assert_eq!(len(&snapshots), 1);
    assert_eq!(
        snapshots[0]["snapshot"],
        json!({"existing": "value", "draft": "updated"})
    );
    assert_eq!(
        flow.state(),
        json!({"existing": "value", "draft": "updated"})
    );
}

#[test]
fn test_tool_result_content_text_unchanged() {
    let tool_return = state_update("Weather: 14°C", &json!({"weather": {"temp": 14}}));
    let content = function_result("c1", json!([tool_return]));
    let mut flow = Flow::new();
    let events = flow.emit(&content);
    let result_events = of_type(&events, "TOOL_CALL_RESULT");
    assert_eq!(len(&result_events), 1);
    assert_eq!(result_events[0]["content"], "Weather: 14°C");
    assert!(!has(&result_events[0]["content"], TOOL_RESULT_STATE));
}

#[test]
fn test_display_payload_routes_to_ui_only() {
    let tool_return = shown_result("Weather: 14°C", json!({"temp": 14, "conditions": "foggy"}));
    let content = function_result("c1", json!([tool_return]));
    let mut flow = Flow::new();
    let events = flow.emit(&content);
    let result_events = of_type(&events, "TOOL_CALL_RESULT");
    assert_eq!(len(&result_events), 1);
    assert_eq!(
        loads(&result_events[0]["content"]),
        json!({"temp": 14, "conditions": "foggy"})
    );
    assert_eq!(last(&flow.results())["content"], "Weather: 14°C");
    assert!(!has(&result_events[0]["content"], TOOL_RESULT_DISPLAY));
    assert!(!has(&last(&flow.results())["content"], TOOL_RESULT_DISPLAY));
}

#[test]
fn test_plain_tool_result_uses_existing_content_for_both_channels() {
    let content = function_result("c1", json!("plain result"));
    let mut flow = Flow::new();
    let events = flow.emit(&content);
    let result_events = of_type(&events, "TOOL_CALL_RESULT");
    assert_eq!(len(&result_events), 1);
    assert_eq!(result_events[0]["content"], "plain result");
    assert_eq!(last(&flow.results())["content"], "plain result");
}

#[test]
fn test_display_only_payload_falls_back_to_llm_content() {
    let tool_return = shown_result("", json!({"temp": 14}));
    let content = function_result("c1", json!([tool_return]));
    let mut flow = Flow::new();
    let events = flow.emit(&content);
    let result_events = of_type(&events, "TOOL_CALL_RESULT");
    assert_eq!(result_events[0]["content"], "{\"temp\": 14}");
    assert_eq!(last(&flow.results())["content"], "{\"temp\": 14}");
}

#[test]
fn test_pre_serialized_display_string_routes_verbatim() {
    let tool_return = shown_result("Weather summary", "{\"temp\":14}");
    let content = function_result("c1", json!([tool_return]));
    let mut flow = Flow::new();
    let events = flow.emit(&content);
    let result_events = of_type(&events, "TOOL_CALL_RESULT");
    assert_eq!(result_events[0]["content"], "{\"temp\":14}");
    assert_eq!(last(&flow.results())["content"], "Weather summary");
}

#[test]
fn test_coexists_with_active_predictive_state_handler() {
    let mut flow = Flow::with_state(&json!({"preexisting": "value"}))
        .predict(&json!({"draft": {"tool": "write_draft", "tool_argument": "body"}}));
    let tool_return = state_update("Draft written", &json!({"draft_final": true}));
    let content = function_result("c1", json!([tool_return]));
    let events = flow.emit(&content);
    let snapshots = of_type(&events, "STATE_SNAPSHOT");
    assert_eq!(len(&snapshots), 1);
    assert_eq!(snapshots[0]["snapshot"]["draft_final"], true);
    assert_eq!(snapshots[0]["snapshot"]["preexisting"], "value");
    assert_eq!(flow.state()["draft_final"], true);
    assert_eq!(flow.state()["preexisting"], "value");
}

#[test]
fn test_predictive_and_deterministic_emit_single_snapshot() {
    let mut flow = Flow::with_state(&json!({"existing": "yes"}))
        .predict(&json!({"draft": {"tool": "write_draft", "tool_argument": "body"}}));
    let tool_return = state_update("ok", &json!({"new_key": 42}));
    let content = function_result("c1", json!([tool_return]));
    let events = flow.emit(&content);
    let snapshots = of_type(&events, "STATE_SNAPSHOT");
    assert_eq!(len(&snapshots), 1);
    assert_eq!(
        snapshots[0]["snapshot"],
        json!({"existing": "yes", "new_key": 42})
    );
}
