use agent_framework_core::types::{FunctionCall, Role};
use agent_framework_github_copilot::copilot_sdk::SessionEvent;
use serde_json::{Value, json};

use crate::common::event;
use crate::part_of;

/// The call that this event becomes.
async fn call_of(data: Value) -> FunctionCall {
    let part = part_of(event("tool.execution_start", &data)).await;
    assert_eq!(part.agent_id.as_deref(), Some("catalog"));
    assert_eq!(part.role, Some(Role::ASSISTANT));
    let raw = part.contents[0].raw.get::<SessionEvent>().unwrap();
    assert_eq!(raw.data, data);
    part.contents[0].as_function_call().unwrap().clone()
}

/// The arguments of a call with these.
async fn arguments_of(arguments: Value) -> Option<Value> {
    let data = json!({ "toolCallId": "call-1", "toolName": "search", "arguments": arguments });
    let call = call_of(data).await;
    assert_eq!(call.call_id, "call-1");
    assert_eq!(call.name, "search");
    call.arguments
        .map(|arguments| Value::from(arguments.to_map()))
}

#[tokio::test]
async fn convert_to_agent_response_update_missing_json_arguments_remain_absent() {
    assert_eq!(arguments_of(Value::Null).await, None);
    let call = call_of(json!({ "toolCallId": "call-1", "toolName": "search" })).await;
    assert_eq!(call.call_id, "call-1");
    assert_eq!(call.arguments, None);
}

#[tokio::test]
async fn convert_to_agent_response_update_scalar_argument_retains_display_value() {
    let arguments = arguments_of(json!("notebooks")).await;
    assert_eq!(arguments, Some(json!({ "value": "notebooks" })));
}

#[tokio::test]
async fn convert_to_agent_response_update_tool_execution_complete_event_with_failure_no_error_produces_default_error_message()
 {
    let data = json!({ "toolCallId": "call-1", "success": false });
    let part = part_of(event("tool.execution_complete", &data)).await;
    assert_eq!(part.role, Some(Role::TOOL));
    let result = part.contents[0].as_function_result().unwrap();
    assert_eq!(result.call_id, "call-1");
    assert_eq!(result.exception.as_deref(), Some("Tool execution failed"));
}

#[tokio::test]
async fn convert_to_agent_response_update_tool_execution_start_event_with_multiple_arguments_parses_all()
 {
    let all = json!({ "table": "incidents", "limit": 10, "filter": "active=true" });
    assert_eq!(arguments_of(all.clone()).await, Some(all));
}

#[tokio::test]
async fn convert_to_agent_response_update_tool_execution_start_event_with_empty_object_arguments_produces_empty_dictionary()
 {
    assert_eq!(arguments_of(json!({})).await, Some(json!({})));
}

/// .NET makes a text of a list. Here it stays a list.
#[tokio::test]
async fn convert_to_agent_response_update_non_object_json_arguments_preserves_value_when_present() {
    for value in [json!("north"), json!([1, 2]), json!(7), json!(false)] {
        let arguments = arguments_of(value.clone()).await;
        assert_eq!(arguments, Some(json!({ "value": value })));
    }
}

#[tokio::test]
async fn convert_to_agent_response_update_tool_execution_start_event_with_nested_json_arguments_parses_top_level()
 {
    let all = json!({ "config": { "timeout": 30 }, "name": "test" });
    assert_eq!(arguments_of(all.clone()).await, Some(all));
}
