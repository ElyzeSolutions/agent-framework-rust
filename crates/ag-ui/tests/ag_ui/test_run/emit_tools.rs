use super::super::support::*;

mod test_flow_state {
    use super::*;

    #[test]
    fn test_default_values() {
        let flow = Flow::new();
        assert!(flow.message_id().is_null());
        assert!(flow.call_id().is_null());
        assert!(!flow.is_waiting());
        assert_eq!(flow.state(), json!({}));
        assert_eq!(flow.text(), "");
        assert_eq!(flow.calls(), json!([]));
        assert_eq!(flow.results(), json!([]));
        assert_eq!(flow.interrupts(), json!([]));
    }

    #[test]
    fn test_get_tool_name() {
        let mut flow = Flow::new();
        flow.open("call_123", "get_weather");
        assert_eq!(flow.0.tool_name("call_123"), Some("get_weather"));
        assert_eq!(flow.0.tool_name("nonexistent"), None);
    }

    #[test]
    fn test_get_tool_name_empty_name() {
        let mut flow = Flow::new();
        flow.open("call_123", "");
        assert_eq!(flow.0.tool_name("call_123"), None);
    }

    #[test]
    fn test_get_pending_without_end() {
        let mut flow = Flow::new();
        for (id, name) in [
            ("call_1", "tool1"),
            ("call_2", "tool2"),
            ("call_3", "tool3"),
        ] {
            flow.open(id, name);
        }
        flow.emit(&function_result("call_1", "done"));
        flow.emit(&function_result("call_3", "done"));
        assert_eq!(flow.open_calls(), json!(["call_2"]));
    }

    #[test]
    fn test_get_pending_without_end_counts_a_reused_id_once() {
        let mut flow = Flow::new();
        flow.open("call_x", "tool");
        flow.emit(&function_result("call_x", "done"));
        assert_eq!(flow.open_calls(), json!([]));
        flow.open("call_x", "tool");
        assert_eq!(flow.open_calls(), json!(["call_x"]));
        assert_eq!(len(&flow.calls()), 2);
    }
}

#[test]
fn test_emit_tool_call_basic() {
    let mut flow = Flow::new();
    let content = json!({
        "type": "function_call",
        "call_id": "call_123",
        "name": "get_weather",
        "arguments": "{\"city\": \"NYC\"}",
    });
    let events = flow.emit(&content);
    assert!(len(&events) >= 1);
    assert_eq!(flow.call_id(), "call_123");
    assert_eq!(flow.0.tool_name("call_123"), Some("get_weather"));
}

#[test]
fn test_emit_tool_call_generates_id() {
    let mut flow = Flow::new();
    let content =
        json!({"type": "function_call", "call_id": "", "name": "test_tool", "arguments": "{}"});
    let events = flow.emit(&content);
    assert!(len(&events) >= 1);
    assert!(is_filled(&flow.call_id()));
}

#[test]
fn test_emit_tool_call_skips_duplicate_full_arguments_replay() {
    let mut flow = Flow::new();
    let full_args = "{\"city\": \"Seattle\"}";
    let content_start = json!({
        "type": "function_call",
        "call_id": "call_dup",
        "name": "get_weather",
        "arguments": full_args,
    });
    let events_start = flow.emit(&content_start);
    assert!(items(&events_start).any(|e| e["type"] == "TOOL_CALL_ARGS"));
    assert_eq!(last(&flow.calls())["function"]["arguments"], full_args);
    let content_replay =
        json!({"type": "function_call", "call_id": "call_dup", "name": "", "arguments": full_args});
    let events_replay = flow.emit(&content_replay);
    let args_events = of_type(&events_replay, "TOOL_CALL_ARGS");
    assert_eq!(args_events, json!([]));
    assert_eq!(last(&flow.calls())["function"]["arguments"], full_args);
}

#[test]
fn test_emit_tool_result_closes_open_message() {
    let mut flow = Flow::new();
    let id = flow.open_message();
    flow.open("call_456", "tool");
    let content = function_result("call_456", json!("tool result"));
    let events = flow.emit(&content);
    assert_eq!(len(&events), 3);
    let text_end_events = of_type(&events, "TEXT_MESSAGE_END");
    assert_eq!(len(&text_end_events), 1);
    assert_eq!(text_end_events[0]["messageId"], id);
    assert!(flow.message_id().is_null());
}

#[test]
fn test_emit_tool_result_no_open_message() {
    let mut flow = Flow::new();
    let content = function_result("call_456", json!("tool result"));
    let events = flow.emit(&content);
    let text_end_events = of_type(&events, "TEXT_MESSAGE_END");
    assert_eq!(len(&text_end_events), 0);
}

#[test]
fn test_emit_tool_result_serializes_non_string_result() {
    let mut flow = Flow::new();
    let content = function_result("call_789", json!({"ok": true, "items": [1, 2]}));
    let events = flow.emit(&content);
    let result_event = items(&events)
        .find(|event| event["type"] == "TOOL_CALL_RESULT")
        .unwrap();
    assert!(result_event["content"].is_string());
    assert!(has(&result_event["content"], "\"ok\": true"));
    assert_eq!(flow.results()[0]["content"], result_event["content"]);
}

#[test]
fn test_emit_content_usage_emits_custom_usage_event() {
    let mut flow = Flow::new();
    let content = json!({
        "type": "usage",
        "usage_details": {"input_token_count": 3, "output_token_count": 2, "total_token_count": 5},
    });
    let events = flow.emit(&content);
    assert_eq!(len(&events), 1);
    assert_eq!(events[0]["type"], "CUSTOM");
    assert_eq!(events[0]["name"], "usage");
    assert_eq!(events[0]["value"]["total_token_count"], 5);
}

mod test_text_message_event_balancing {
    use super::*;

    #[test]
    fn test_tool_only_flow_produces_balanced_events() {
        let mut flow = Flow::new();
        let mut all_events = json!([]);
        let func_call_content = json!({
            "type": "function_call",
            "call_id": "call_weather",
            "name": "get_weather",
            "arguments": "{\"city\": \"Seattle\"}",
        });
        push(&mut all_events, as_json(flow.0.open_message()));
        extend(&mut all_events, &flow.emit(&func_call_content));
        let func_result_content = function_result(
            "call_weather",
            json!("{\"temp\": 55, \"conditions\": \"rainy\"}"),
        );
        extend(&mut all_events, &flow.emit(&func_result_content));
        assert!(flow.message_id().is_null());
        let text_content =
            json!({"type": "text", "text": "The weather in Seattle is 55°F and rainy."});
        extend(&mut all_events, &flow.emit(&text_content));
        assert!(is_filled(&flow.message_id()));
        extend(&mut all_events, &flow.finish());
        let start_events = of_type(&all_events, "TEXT_MESSAGE_START");
        let end_events = of_type(&all_events, "TEXT_MESSAGE_END");
        assert_eq!(len(&start_events), 2);
        assert_eq!(len(&end_events), 2);
        let at = |name: &str| {
            types(&all_events)
                .iter()
                .position(|kind| kind == name)
                .unwrap()
        };
        let second_start = types(&all_events)
            .iter()
            .rposition(|kind| kind == "TEXT_MESSAGE_START")
            .unwrap();
        assert!(at("TEXT_MESSAGE_END") < second_start);
    }

    #[test]
    fn test_text_then_tool_flow() {
        let mut flow = Flow::new();
        let mut all_events = json!([]);
        let text1 = json!({"type": "text", "text": "Let me check the weather for you."});
        extend(&mut all_events, &flow.emit(&text1));
        assert!(is_filled(&flow.message_id()));
        let first_msg_id = flow.message_id();
        let func_call = json!({
            "type": "function_call",
            "call_id": "call_1",
            "name": "get_weather",
            "arguments": "{}",
        });
        extend(&mut all_events, &flow.emit(&func_call));
        let func_result = function_result("call_1", json!("sunny"));
        extend(&mut all_events, &flow.emit(&func_result));
        assert!(flow.message_id().is_null());
        let end_events_so_far = of_type(&all_events, "TEXT_MESSAGE_END");
        assert_eq!(len(&end_events_so_far), 1);
        assert_eq!(end_events_so_far[0]["messageId"], first_msg_id);
        let text2 = json!({"type": "text", "text": "The weather is sunny!"});
        extend(&mut all_events, &flow.emit(&text2));
        extend(&mut all_events, &flow.finish());
        let start_events = of_type(&all_events, "TEXT_MESSAGE_START");
        let end_events = of_type(&all_events, "TEXT_MESSAGE_END");
        assert_eq!(len(&start_events), 2);
        assert_eq!(len(&end_events), 2);
    }
}
