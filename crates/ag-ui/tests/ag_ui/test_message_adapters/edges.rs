use super::*;

#[test]
fn test_agui_tool_message_action_execution_id_fallback() {
    let messages =
        read(&json!([{"role": "tool", "content": "result data", "actionExecutionId": "action_1"}]));
    assert_eq!(len(&messages), 1);
    assert_eq!(messages[0]["contents"][0]["type"], "function_result");
    assert_eq!(messages[0]["contents"][0]["call_id"], "action_1");
}

#[test]
fn test_agui_tool_message_result_key_instead_of_content() {
    let messages = read(&json!([{"role": "tool", "result": "the result", "toolCallId": "c1"}]));
    assert_eq!(len(&messages), 1);
    assert_eq!(messages[0]["contents"][0]["result"], "the result");
}

#[test]
fn test_agui_tool_message_dict_content() {
    let messages =
        read(&json!([{"role": "tool", "content": {"key": "value"}, "toolCallId": "c1"}]));
    assert_eq!(len(&messages), 1);
    assert_eq!(messages[0]["contents"][0]["type"], "function_result");
}

#[test]
fn test_agui_tool_message_list_content() {
    let messages =
        read(&json!([{"role": "tool", "content": ["item1", "item2"], "toolCallId": "c1"}]));
    assert_eq!(len(&messages), 1);
    assert_eq!(messages[0]["contents"][0]["type"], "function_result");
}

#[test]
fn test_agui_action_execution_id_without_role() {
    let messages = read(&json!([{"actionExecutionId": "action_1", "result": "tool result"}]));
    assert_eq!(len(&messages), 1);
    assert_eq!(messages[0]["role"], "tool");
    assert_eq!(messages[0]["contents"][0]["call_id"], "action_1");
}

#[test]
fn test_agui_non_dict_tool_call_skipped() {
    let messages = read(&json!([{
        "role": "assistant",
        "content": "",
        "tool_calls": [
            "not_a_dict",
            {"id": "call_1", "type": "function", "function": {"name": "fn", "arguments": "{}"}},
        ],
    }]));
    assert_eq!(len(&messages), 1);
    let func_calls = items(&messages[0]["contents"])
        .filter(|c| c["type"] == "function_call")
        .cloned()
        .collect::<Value>();
    assert_eq!(len(&func_calls), 1);
}

#[test]
fn test_agui_empty_content_default() {
    let messages = read(&json!([{"role": "user"}]));
    assert_eq!(len(&messages), 1);
    assert_eq!(len(&messages[0]["contents"]), 1);
    assert_eq!(messages[0]["contents"][0]["text"], "");
}

#[test]
fn test_agui_dict_tool_msg_without_tool_call_id() {
    let result = store(&json!([{"role": "tool", "content": "result"}]));
    assert_eq!(len(&result), 1);
    assert_eq!(result[0]["toolCallId"], "");
}

#[test]
fn test_snapshot_argument_serialization_none() {
    let result = store(&json!([{
        "role": "assistant",
        "content": "",
        "tool_calls": [{"id": "c1", "type": "function", "function": {"name": "fn", "arguments": null}}],
    }]));
    let tc = &result[0]["tool_calls"][0];
    assert_eq!(tc["function"]["arguments"], "");
}

#[test]
fn test_snapshot_argument_serialization_object() {
    let result = store(&json!([{
        "role": "assistant",
        "content": "",
        "tool_calls": [{
            "id": "c1",
            "type": "function",
            "function": {"name": "fn", "arguments": {"key": "val"}},
        }],
    }]));
    let tc = &result[0]["tool_calls"][0];
    assert_eq!(tc["function"]["arguments"], "{\"key\": \"val\"}");
}

#[test]
fn test_snapshot_tool_call_id_normalization() {
    let result = store(&json!([{"role": "tool", "content": "result", "tool_call_id": "c1"}]));
    assert_eq!(result[0]["toolCallId"], "c1");
    assert!(!has(&result[0], "tool_call_id"));
}

#[test]
fn test_agui_to_framework_dict_tool_msg_without_tool_call_id() {
    let result = write(&json!([{"role": "tool", "content": "result"}]));
    assert_eq!(len(&result), 1);
    assert_eq!(result[0]["toolCallId"], "");
}

#[test]
fn test_snapshot_none_content() {
    let result = store(&json!([{"role": "user", "content": null}]));
    assert_eq!(result[0]["content"], "");
}

#[test]
fn test_sanitize_confirm_changes_with_approval_accepted() {
    let assistant_msg = json!({
        "role": "assistant",
        "contents": [
            {"type": "function_call", "call_id": "c1", "name": "tool_a", "arguments": "{}"},
            {
                "type": "function_call",
                "call_id": "c2",
                "name": "confirm_changes",
                "arguments": "{\"function_call_id\":\"c1\"}",
            },
        ],
    });
    let user_msg = json!({
        "role": "user",
        "contents": [{
            "type": "function_approval_response",
            "approved": true,
            "id": "a1",
            "function_call": {"type": "function_call", "call_id": "c1", "name": "tool_a", "arguments": "{}"},
        }],
    });
    let result = repair(&json!([assistant_msg, user_msg]));
    assert!(len(&result) >= 1);
}

#[test]
fn test_sanitize_json_accepted_text_for_pending_confirm() {
    let assistant_msg = json!({
        "role": "assistant",
        "contents": [{"type": "function_call", "call_id": "c1", "name": "tool_a", "arguments": "{}"}],
    });
    let tool_msg = json!({"role": "tool", "contents": [function_result("c1", json!("done"))]});
    let user_msg =
        json!({"role": "user", "contents": [{"type": "text", "text": "Continue please"}]});
    let result = repair(&json!([assistant_msg, tool_msg, user_msg]));
    assert_eq!(len(&result), 3);
}

#[test]
fn test_parse_multimodal_media_part_no_data_no_url() {
    let result = medium(&json!({"type": "image"}));
    assert!(result.is_null());
}

#[test]
fn test_parse_multimodal_media_part_binary_source_type() {
    let result = medium(
        &json!({"type": "image", "source": {"type": "binary", "data": "data:image/png;base64,abc"}}),
    );
    assert!(!result.is_null());
    assert_eq!(result["uri"], "data:image/png;base64,abc");
}

#[test]
fn test_snapshot_non_dict_item_in_content_list() {
    let result = store(&json!([{"role": "user", "content": [42, "text"]}]));
    assert!(result[0]["content"].is_string());
}

#[test]
fn test_snapshot_non_dict_tool_call_skipped() {
    let result = store(&json!([{
        "role": "assistant",
        "content": "",
        "tool_calls": [
            "not_a_dict",
            {"id": "c1", "type": "function", "function": {"name": "fn", "arguments": "{}"}},
        ],
    }]));
    assert_eq!(len(&result), 1);
}

#[test]
fn test_snapshot_tool_call_without_function_payload() {
    let result = store(&json!([
        {"role": "assistant", "content": "", "tool_calls": [{"id": "c1", "type": "function"}]},
    ]));
    assert_eq!(len(&result), 1);
}

#[test]
fn test_agui_to_framework_action_name_without_role() {
    let messages =
        read(&json!([{"actionName": "get_weather", "result": "Sunny", "toolCallId": "c1"}]));
    assert_eq!(len(&messages), 1);
    assert_eq!(messages[0]["role"], "tool");
}

#[test]
fn test_agui_to_framework_tool_message_content_none() {
    let messages = read(
        &json!([{"role": "tool", "content": null, "result": "fallback_result", "toolCallId": "c1"}]),
    );
    assert_eq!(len(&messages), 1);
    assert_eq!(messages[0]["contents"][0]["result"], "fallback_result");
}

#[test]
fn test_agui_fresh_approval_is_still_processed() {
    let messages_input = json!([
        {"role": "user", "content": "What time is it?", "id": "msg_1"},
        {
            "role": "assistant",
            "content": "",
            "tool_calls": [{
                "id": "call_456",
                "type": "function",
                "function": {"name": "get_datetime", "arguments": "{}"},
            }],
            "id": "msg_2",
        },
        {
            "role": "tool",
            "content": dumps(&json!({"accepted": true})),
            "toolCallId": "call_456",
            "id": "msg_3",
        },
    ]);
    let messages = read(&messages_input);
    let approval_contents = items(&messages)
        .flat_map(|msg| {
            items(&msg["contents"])
                .filter(|content| content["type"] == "function_approval_response")
        })
        .cloned()
        .collect::<Value>();
    assert_eq!(len(&approval_contents), 1);
    assert_eq!(approval_contents[0]["approved"], true);
    assert!(!approval_contents[0]["function_call"].is_null());
    assert_eq!(
        approval_contents[0]["function_call"]["name"],
        "get_datetime"
    );
}
