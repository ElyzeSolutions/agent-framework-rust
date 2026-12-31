use super::super::support::*;

#[test]
fn test_emit_oauth_consent_request() {
    let content = json!({
        "type": "oauth_consent_request",
        "consent_link": "https://login.microsoftonline.com/consent",
    });
    let mut flow = Flow::new();
    let events = flow.emit(&content);
    assert_eq!(len(&events), 1);
    assert_eq!(events[0]["type"], "CUSTOM");
    assert_eq!(events[0]["name"], "oauth_consent_request");
    assert_eq!(
        events[0]["value"],
        json!({"consent_link": "https://login.microsoftonline.com/consent"})
    );
}

#[test]
fn test_emit_oauth_consent_request_no_link() {
    let content = json!({"type": "oauth_consent_request"});
    let mut flow = Flow::new();
    let events = flow.emit(&content);
    assert_eq!(len(&events), 0);
}

mod test_emit_mcp_tool_call {
    use super::*;

    #[test]
    fn test_produces_start_and_args_events() {
        let mut flow = Flow::new();
        flow.emit(&json!({"type": "text", "text": "Before MCP call."}));
        let text_message_id = flow.message_id();
        let content = json!({
            "type": "mcp_server_tool_call",
            "call_id": "mcp_call_1",
            "tool_name": "search",
            "server_name": "brave",
            "arguments": {"query": "weather"},
        });
        let events = flow.emit(&content);
        assert_eq!(len(&events), 2);
        assert_eq!(events[0]["type"], "TOOL_CALL_START");
        assert_eq!(events[0]["toolCallId"], "mcp_call_1");
        assert_eq!(events[0]["toolCallName"], "search");
        assert_eq!(events[1]["type"], "TOOL_CALL_ARGS");
        assert_eq!(events[1]["toolCallId"], "mcp_call_1");
        assert!(has(&events[1]["delta"], "weather"));
        let snapshot = flow.snapshot(&json!([]));
        assert_eq!(len(&snapshot["messages"]), 2);
        assert_eq!(events[0]["parentMessageId"], snapshot["messages"][1]["id"]);
        assert_ne!(events[0]["parentMessageId"], text_message_id);
    }

    #[test]
    fn test_tracks_in_flow_state() {
        let mut flow = Flow::new();
        let content = json!({
            "type": "mcp_server_tool_call",
            "call_id": "mcp_call_2",
            "tool_name": "get_file",
            "arguments": "{\"path\": \"/tmp/test.txt\"}",
        });
        flow.emit(&content);
        assert_eq!(len(&flow.calls()), 1);
        assert_eq!(flow.calls()[0]["id"], "mcp_call_2");
        assert_eq!(last(&flow.calls())["function"]["name"], "get_file");
        assert_eq!(
            last(&flow.calls())["function"]["arguments"],
            "{\"path\": \"/tmp/test.txt\"}"
        );
    }

    #[test]
    fn test_no_server_name_uses_tool_name_only() {
        let mut flow = Flow::new();
        let content = json!({"type": "mcp_server_tool_call", "call_id": "mcp_call_3", "tool_name": "list_files"});
        let events = flow.emit(&content);
        assert_eq!(events[0]["toolCallName"], "list_files");
    }

    #[test]
    fn test_no_arguments_skips_args_event() {
        let mut flow = Flow::new();
        let content =
            json!({"type": "mcp_server_tool_call", "call_id": "mcp_call_4", "tool_name": "ping"});
        let events = flow.emit(&content);
        assert_eq!(len(&events), 1);
        assert_eq!(events[0]["type"], "TOOL_CALL_START");
    }

    #[test]
    fn test_generates_id_when_missing() {
        let mut flow = Flow::new();
        let content =
            json!({"type": "mcp_server_tool_call", "call_id": "", "tool_name": "test_tool"});
        let events = flow.emit(&content);
        assert!(len(&events) >= 1);
        assert!(!events[0]["toolCallId"].is_null());
        assert_ne!(events[0]["toolCallId"], "");
        assert_eq!(events[0]["toolCallName"], "test_tool");
    }

    #[test]
    fn test_missing_tool_name_falls_back_to_mcp_tool() {
        let mut flow = Flow::new();
        let content = json!({"type": "mcp_server_tool_call", "call_id": ""});
        let events = flow.emit(&content);
        assert!(len(&events) >= 1);
        assert_eq!(events[0]["toolCallName"], "mcp_tool");
    }
}

mod test_emit_mcp_tool_result {
    use super::*;

    #[test]
    fn test_produces_end_and_result_events() {
        let mut flow = Flow::new();
        flow.open("mcp_call_1", "mcp_tool");
        let content = mcp_result(
            "mcp_call_1",
            json!({"results": [{"title": "Weather", "url": "https://example.com"}]}),
        );
        let events = flow.emit(&content);
        assert_eq!(len(&events), 2);
        assert_eq!(events[0]["type"], "TOOL_CALL_END");
        assert_eq!(events[0]["toolCallId"], "mcp_call_1");
        assert_eq!(events[1]["type"], "TOOL_CALL_RESULT");
        assert_eq!(events[1]["toolCallId"], "mcp_call_1");
        assert!(has(&events[1]["content"], "Weather"));
    }

    #[test]
    fn test_tracks_in_flow_state() {
        let mut flow = Flow::new();
        let content = mcp_result("mcp_call_5", json!("Success"));
        flow.emit(&content);
        assert_eq!(len(&flow.results()), 1);
        assert_eq!(flow.results()[0]["toolCallId"], "mcp_call_5");
        assert_eq!(flow.results()[0]["content"], "Success");
    }

    #[test]
    fn test_no_call_id_returns_empty() {
        let mut flow = Flow::new();
        let content = json!({"type": "mcp_server_tool_result", "call_id": "", "output": "data"});
        let events = flow.emit(&content);
        assert_eq!(events, json!([]));
    }

    #[test]
    fn test_serializes_non_string_output() {
        let mut flow = Flow::new();
        flow.open("mcp_call_6", "mcp_tool");
        let content = mcp_result("mcp_call_6", json!({"key": "value", "count": 42}));
        let events = flow.emit(&content);
        let result_event = &events[1];
        assert!(result_event["content"].is_string());
        assert!(has(&result_event["content"], "\"key\": \"value\""));
    }

    #[test]
    fn test_output_none_falls_back_to_empty_string() {
        let mut flow = Flow::new();
        flow.open("mcp_call_none", "mcp_tool");
        let content = json!({"type": "mcp_server_tool_result", "call_id": "mcp_call_none"});
        let events = flow.emit(&content);
        assert_eq!(len(&events), 2);
        assert_eq!(events[1]["type"], "TOOL_CALL_RESULT");
        assert_eq!(events[1]["content"], "");
    }

    #[test]
    fn test_resets_flow_state_like_emit_tool_result() {
        let mut flow = Flow::new();
        flow.emit(&json!({"type": "text", "text": "Let me search for that..."}));
        let id = flow.message_id();
        flow.open("mcp_call_7", "brave/search");
        let content = mcp_result("mcp_call_7", json!("search results"));
        let events = flow.emit(&content);
        assert!(flow.call_id().is_null());
        assert!(flow.message_id().is_null());
        assert_eq!(flow.text(), "");
        let text_end_events = of_type(&events, "TEXT_MESSAGE_END");
        assert_eq!(len(&text_end_events), 1);
        assert_eq!(text_end_events[0]["messageId"], id);
    }

    #[test]
    fn test_no_open_message_skips_text_end() {
        let mut flow = Flow::new();
        let content = mcp_result("mcp_call_8", json!("result"));
        let events = flow.emit(&content);
        let text_end_events = of_type(&events, "TEXT_MESSAGE_END");
        assert_eq!(len(&text_end_events), 0);
    }

    #[test]
    fn test_predictive_handler_emits_state_snapshot() {
        let mut flow =
            Flow::new().predict(&json!({"doc": {"tool": "write", "tool_argument": "text"}}));
        flow.emit(&json!({"type": "function_call", "call_id": "mcp_call_9", "name": "write", "arguments": {"text": "hello"}}));
        let content = mcp_result("mcp_call_9", json!("done"));
        let events = flow.emit(&content);
        let snapshot_events = of_type(&events, "STATE_SNAPSHOT");
        assert_eq!(len(&snapshot_events), 1);
        assert_eq!(snapshot_events[0]["snapshot"], json!({"doc": "hello"}));
    }
}

mod test_emit_content_mcp_routing {
    use super::*;

    #[test]
    fn test_routes_mcp_server_tool_call() {
        let mut flow = Flow::new();
        let content = json!({
            "type": "mcp_server_tool_call",
            "call_id": "route_test_1",
            "tool_name": "test_tool",
            "server_name": "test_server",
        });
        let events = flow.emit(&content);
        assert!(len(&events) >= 1);
        assert_eq!(events[0]["type"], "TOOL_CALL_START");
        assert_eq!(events[0]["toolCallName"], "test_tool");
    }

    #[test]
    fn test_routes_mcp_server_tool_result() {
        let mut flow = Flow::new();
        flow.open("route_test_2", "mcp_tool");
        let content = mcp_result("route_test_2", json!("result data"));
        let events = flow.emit(&content);
        assert_eq!(len(&events), 2);
        assert_eq!(events[0]["type"], "TOOL_CALL_END");
        assert_eq!(events[1]["type"], "TOOL_CALL_RESULT");
    }

    #[test]
    fn test_routes_text_reasoning() {
        let mut flow = Flow::new();
        let content = json!({"type": "text_reasoning", "text": "I need to think about this..."});
        let events = flow.emit(&content);
        assert_eq!(len(&events), 3);
        assert_eq!(events[0]["type"], "REASONING_START");
        assert_eq!(events[1]["type"], "REASONING_MESSAGE_START");
        assert_eq!(events[2]["type"], "REASONING_MESSAGE_CONTENT");
    }
}
