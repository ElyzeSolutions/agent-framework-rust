use super::*;

#[test]
fn test_extract_text_from_contents_empty() {
    let result = text_in(&json!([]));
    assert_eq!(result, "");
}

#[test]
fn test_extract_text_from_contents_multiple() {
    let contents = json!([{"type": "text", "text": "Hello "}, {"type": "text", "text": "World"}]);
    let result = text_in(&contents);
    assert_eq!(result, "Hello World");
}

#[test]
fn test_extract_text_from_contents_non_text() {
    let contents = json!([
        {"type": "text", "text": "Hello"},
        {"type": "function_call", "call_id": "call_1", "name": "tool", "arguments": "{}"},
    ]);
    let result = text_in(&contents);
    assert_eq!(result, "Hello");
}

#[test]
fn test_agui_to_agent_framework_with_tool_calls() {
    let messages = json!([{
        "role": "assistant",
        "content": "",
        "tool_calls": [{
            "id": "call_123",
            "type": "function",
            "function": {"name": "get_weather", "arguments": "{\"city\": \"NYC\"}"},
        }],
    }]);
    let result = read(&messages);
    assert_eq!(len(&result), 1);
    assert_eq!(len(&result[0]["contents"]), 1);
    assert_eq!(result[0]["contents"][0]["type"], "function_call");
    assert_eq!(result[0]["contents"][0]["name"], "get_weather");
}

#[test]
fn test_agui_to_agent_framework_tool_result() {
    let messages = json!([
        {
            "role": "assistant",
            "content": "",
            "tool_calls": [{
                "id": "call_123",
                "type": "function",
                "function": {"name": "get_weather", "arguments": "{}"},
            }],
        },
        {"role": "tool", "content": "Sunny", "toolCallId": "call_123"},
    ]);
    let result = read(&messages);
    assert_eq!(len(&result), 2);
    let tool_msg = &result[1];
    assert_eq!(tool_msg["role"], "tool");
    assert_eq!(tool_msg["contents"][0]["type"], "function_result");
    assert_eq!(tool_msg["contents"][0]["result"], "Sunny");
}

#[test]
fn test_agui_messages_to_snapshot_format_empty() {
    let result = store(&json!([]));
    assert_eq!(result, json!([]));
}

#[test]
fn test_agui_messages_to_snapshot_format_basic() {
    let messages = json!([
        {"role": "user", "content": "Hello", "id": "msg_1"},
        {"role": "assistant", "content": "Hi there", "id": "msg_2"},
    ]);
    let result = store(&messages);
    assert_eq!(len(&result), 2);
    assert_eq!(result[0]["role"], "user");
    assert_eq!(result[0]["content"], "Hello");
    assert_eq!(result[1]["role"], "assistant");
    assert_eq!(result[1]["content"], "Hi there");
}
