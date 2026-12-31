use super::*;

#[test]
fn test_agui_to_agent_framework_basic() {
    let sample_agui_message = json!({"role": "user", "content": "Hello", "id": "msg-123"});
    let messages = read(&json!([sample_agui_message]));
    assert_eq!(len(&messages), 1);
    assert_eq!(messages[0]["role"], "user");
    assert_eq!(messages[0]["message_id"], "msg-123");
}

#[test]
fn test_agent_framework_to_agui_basic() {
    let sample_agent_framework_message = json!({
        "role": "user", "contents": [{"type": "text", "text": "Hello"}], "message_id": "msg-123"
    });
    let messages = write(&json!([sample_agent_framework_message]));
    assert_eq!(len(&messages), 1);
    assert_eq!(messages[0]["role"], "user");
    assert_eq!(messages[0]["content"], "Hello");
    assert_eq!(messages[0]["id"], "msg-123");
}

#[test]
fn test_agent_framework_to_agui_preserves_uri_content() {
    let message = json!({
        "role": "user",
        "contents": [uri("https://example.com/cat.png", Some("image/png"))],
        "message_id": "msg-uri",
    });
    assert_eq!(
        write(&json!([message])),
        json!([{
            "id": "msg-uri",
            "role": "user",
            "content": [{
                "type": "image",
                "source": {"type": "url", "value": "https://example.com/cat.png", "mimeType": "image/png"},
            }],
        }])
    );
}

#[test]
fn test_agent_framework_to_agui_converts_data_uri_to_inline_data_source() {
    let message =
        json!({"role": "user", "contents": [data(b"abc", "image/png")], "message_id": "msg-data"});
    assert_eq!(
        write(&json!([message]))[0]["content"],
        json!([{
            "type": "image",
            "source": {"type": "data", "value": "YWJj", "mimeType": "image/png"},
        }])
    );
}

#[test]
fn test_agent_framework_to_agui_preserves_non_base64_data_uri_as_url_source() {
    let data_uri = "data:text/plain,hello%20world";
    let message = json!({
        "role": "user",
        "contents": [uri(data_uri, Some("text/plain"))],
        "message_id": "msg-data-uri",
    });
    assert_eq!(
        write(&json!([message]))[0]["content"],
        json!([{
            "type": "document",
            "source": {"type": "url", "value": data_uri, "mimeType": "text/plain"},
        }])
    );
}

#[test]
fn test_agent_framework_to_agui_preserves_mixed_content_order() {
    let message = json!({
        "role": "user",
        "contents": [
            {"type": "text", "text": "before"},
            uri("https://example.com/cat.png", Some("image/png")),
            {"type": "text", "text": "after"},
            data(b"abc", "application/pdf"),
        ],
        "message_id": "msg-mixed",
    });
    assert_eq!(
        write(&json!([message]))[0]["content"],
        json!([
            {"type": "text", "text": "before"},
            {
                "type": "image",
                "source": {"type": "url", "value": "https://example.com/cat.png", "mimeType": "image/png"},
            },
            {"type": "text", "text": "after"},
            {
                "type": "document",
                "source": {"type": "data", "value": "YWJj", "mimeType": "application/pdf"},
            },
        ])
    );
}

#[test]
fn test_agent_framework_to_agui_keeps_assistant_content_as_text() {
    let message = json!({
        "role": "assistant",
        "contents": [
            {"type": "text", "text": "answer"},
            uri("https://example.com/cat.png", Some("image/png")),
        ],
        "message_id": "msg-assistant",
    });
    assert_eq!(write(&json!([message]))[0]["content"], "answer");
}

#[test]
fn test_agent_framework_to_agui_preserves_mcp_host_payload_after_reload() {
    let host_payload = json!({
        "content": [{"type": "text", "text": "Summary"}],
        "structuredContent": {"image_url": "https://example.test/widget.png"},
        "isError": false,
    });
    let tool_return = json!({
        "type": "text",
        "text": "Summary",
        "additional_properties": {MCP_HOST_PAYLOAD: host_payload},
    });
    let message = json!({
        "role": "tool",
        "contents": [function_result("mcp-1", json!([tool_return]))],
        "message_id": "message-1",
    });
    let restored_message = message.clone();
    let outbound = write(&json!([restored_message]));
    let converted = write_for_screen(&json!([restored_message]));
    assert_eq!(restored_message["contents"][0]["result"], "Summary");
    assert_eq!(outbound[0]["content"], "Summary");
    assert!(!has(&outbound[0], MCP_RESULT));
    assert!(!has(&outbound[0], HOST_PAYLOAD));
    assert!(!has(&outbound[0], MODEL_CONTENT));
    assert_eq!(loads(&converted[0]["content"]), host_payload);
    assert_eq!(converted[0]["toolCallId"], "mcp-1");
    assert!(!has(&converted[0], HOST_PAYLOAD));
    let provider_messages = read(&converted);
    assert_eq!(provider_messages[0]["contents"][0]["result"], "Summary");
}
