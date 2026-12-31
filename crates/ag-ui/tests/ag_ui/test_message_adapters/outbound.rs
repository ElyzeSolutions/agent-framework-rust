use super::*;

#[test]
fn test_agui_with_tool_calls_to_agent_framework() {
    let agui_msg = json!({
        "role": "assistant",
        "content": "Calling tool",
        "tool_calls": [{
            "id": "call-123",
            "type": "function",
            "function": {"name": "get_weather", "arguments": {"location": "Seattle"}},
        }],
        "id": "msg-789",
    });
    let messages = read(&json!([agui_msg]));
    assert_eq!(len(&messages), 1);
    let msg = &messages[0];
    assert_eq!(msg["role"], "assistant");
    assert_eq!(msg["message_id"], "msg-789");
    assert_eq!(msg["contents"][0]["type"], "text");
    assert_eq!(msg["contents"][0]["text"], "Calling tool");
    assert_eq!(msg["contents"][1]["type"], "function_call");
    assert_eq!(msg["contents"][1]["call_id"], "call-123");
    assert_eq!(msg["contents"][1]["name"], "get_weather");
    assert_eq!(
        msg["contents"][1]["arguments"],
        json!({"location": "Seattle"})
    );
}

#[test]
fn test_agent_framework_to_agui_with_tool_calls() {
    let msg = json!({
        "role": "assistant",
        "contents": [
            {"type": "text", "text": "Calling tool"},
            {
                "type": "function_call",
                "call_id": "call-123",
                "name": "search",
                "arguments": {"query": "test"},
            },
        ],
        "message_id": "msg-456",
    });
    let messages = write(&json!([msg]));
    assert_eq!(len(&messages), 1);
    let agui_msg = &messages[0];
    assert_eq!(agui_msg["role"], "assistant");
    assert_eq!(agui_msg["content"], "Calling tool");
    assert!(has(agui_msg, "tool_calls"));
    assert_eq!(len(&agui_msg["tool_calls"]), 1);
    assert_eq!(agui_msg["tool_calls"][0]["id"], "call-123");
    assert_eq!(agui_msg["tool_calls"][0]["type"], "function");
    assert_eq!(agui_msg["tool_calls"][0]["function"]["name"], "search");
    assert_eq!(
        agui_msg["tool_calls"][0]["function"]["arguments"],
        json!({"query": "test"})
    );
}

#[test]
fn test_agent_framework_to_agui_multiple_text_contents() {
    let msg = json!({
        "role": "assistant",
        "contents": [{"type": "text", "text": "Part 1 "}, {"type": "text", "text": "Part 2"}],
    });
    let messages = write(&json!([msg]));
    assert_eq!(len(&messages), 1);
    assert_eq!(messages[0]["content"], "Part 1 Part 2");
}

#[test]
fn test_agent_framework_to_agui_no_message_id() {
    let msg = json!({"role": "user", "contents": [{"type": "text", "text": "Hello"}]});
    let messages = write(&json!([msg]));
    assert_eq!(len(&messages), 1);
    assert!(has(&messages[0], "id"));
    assert!(is_filled(&messages[0]["id"]));
    assert!(len(&messages[0]["id"]) > 0);
}

#[test]
fn test_agent_framework_to_agui_system_role() {
    let msg = json!({"role": "system", "contents": [{"type": "text", "text": "System"}]});
    let messages = write(&json!([msg]));
    assert_eq!(len(&messages), 1);
    assert_eq!(messages[0]["role"], "system");
}

#[test]
fn test_extract_text_from_contents() {
    let contents = json!([{"type": "text", "text": "Hello "}, {"type": "text", "text": "World"}]);
    let result = text_in(&contents);
    assert_eq!(result, "Hello World");
}

#[test]
fn test_extract_text_from_empty_contents() {
    let result = text_in(&json!([]));
    assert_eq!(result, "");
}

#[test]
fn test_agent_framework_to_agui_function_result_dict() {
    let msg = json!({
        "role": "tool",
        "contents": [function_result("call-123", json!("{\"key\": \"value\", \"count\": 42}"))],
        "message_id": "msg-789",
    });
    let messages = write(&json!([msg]));
    assert_eq!(len(&messages), 1);
    let agui_msg = &messages[0];
    assert_eq!(agui_msg["role"], "tool");
    assert_eq!(agui_msg["toolCallId"], "call-123");
    assert_eq!(agui_msg["content"], "{\"key\": \"value\", \"count\": 42}");
}

#[test]
fn test_agent_framework_to_agui_function_result_none() {
    let msg = json!({
        "role": "tool",
        "contents": [function_result("call-123", json!(null))],
        "message_id": "msg-789",
    });
    let messages = write(&json!([msg]));
    assert_eq!(len(&messages), 1);
    let agui_msg = &messages[0];
    assert_eq!(agui_msg["content"], "");
}

#[test]
fn test_agent_framework_to_agui_function_result_string() {
    let msg = json!({
        "role": "tool",
        "contents": [function_result("call-123", json!("plain text result"))],
        "message_id": "msg-789",
    });
    let messages = write(&json!([msg]));
    assert_eq!(len(&messages), 1);
    let agui_msg = &messages[0];
    assert_eq!(agui_msg["content"], "plain text result");
}

#[test]
fn test_agent_framework_to_agui_function_result_empty_list() {
    let msg = json!({
        "role": "tool",
        "contents": [function_result("call-123", json!("[]"))],
        "message_id": "msg-789",
    });
    let messages = write(&json!([msg]));
    assert_eq!(len(&messages), 1);
    let agui_msg = &messages[0];
    assert_eq!(agui_msg["content"], "[]");
}

#[test]
fn test_agent_framework_to_agui_function_result_single_text_content() {
    let msg = json!({
        "role": "tool",
        "contents": [function_result("call-123", json!("[\"Hello from MCP!\"]"))],
        "message_id": "msg-789",
    });
    let messages = write(&json!([msg]));
    assert_eq!(len(&messages), 1);
    let agui_msg = &messages[0];
    assert_eq!(agui_msg["content"], "[\"Hello from MCP!\"]");
}

#[test]
fn test_agent_framework_to_agui_function_result_multiple_text_contents() {
    let msg = json!({
        "role": "tool",
        "contents": [function_result("call-123", json!("[\"First result\", \"Second result\"]"))],
        "message_id": "msg-789",
    });
    let messages = write(&json!([msg]));
    assert_eq!(len(&messages), 1);
    let agui_msg = &messages[0];
    assert_eq!(agui_msg["content"], "[\"First result\", \"Second result\"]");
}
