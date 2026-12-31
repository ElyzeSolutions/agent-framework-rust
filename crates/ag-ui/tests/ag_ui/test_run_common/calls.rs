use super::super::support::*;

mod test_reasoning_coalescing {
    use super::*;

    #[test]
    fn test_reasoning_coalesces_without_content_id() {
        let mut flow = Flow::new();
        let events1 = flow.emit(&json!({"type": "text_reasoning", "text": "First"}));
        let events2 = flow.emit(&json!({"type": "text_reasoning", "text": " chunk"}));
        let events3 = flow.emit(&json!({"type": "text_reasoning", "text": " here."}));
        let all_events = chain(&[events1, events2, events3]);
        let content_events = of_type(&all_events, "REASONING_MESSAGE_CONTENT");
        let ids = set(&each(&content_events, "messageId"));
        assert_eq!(ids.len(), 1);
        let start_events = items(&all_events)
            .filter(|event| {
                event["type"] == "REASONING_START" || event["type"] == "REASONING_MESSAGE_START"
            })
            .cloned()
            .collect::<Value>();
        assert_eq!(len(&start_events), 2);
    }

    #[test]
    fn test_reasoning_respects_explicit_content_id() {
        let mut flow = Flow::new();
        let custom_id = "my-custom-reasoning-id";
        let events =
            flow.emit(&json!({"type": "text_reasoning", "id": custom_id, "text": "thinking"}));
        let content_events = of_type(&events, "REASONING_MESSAGE_CONTENT");
        assert!(items(&content_events).all(|e| e["messageId"] == custom_id));
    }

    #[test]
    fn test_new_turn_gets_new_reasoning_id() {
        let mut flow = Flow::new();
        flow.emit(&json!({"type": "text_reasoning", "text": "Turn 1"}));
        let id1 = last(&flow.reasoning())["id"].clone();
        flow.finish();
        flow.emit(&json!({"type": "text_reasoning", "text": "Turn 2"}));
        let id2 = last(&flow.reasoning())["id"].clone();
        assert!(is_filled(&id1));
        assert!(is_filled(&id2));
        assert_ne!(id1, id2);
    }
}

#[test]
fn test_replayed_declaration_only_calls_start_each_tool_call_once() {
    let mut flow = Flow::new();
    let streamed = json!([
        {
            "type": "function_call",
            "call_id": "call_a",
            "name": "get_weather",
            "arguments": "{\"city\": \"NYC\"}",
        },
        {
            "type": "function_call",
            "call_id": "call_b",
            "name": "get_time",
            "arguments": "{\"zone\": \"UTC\"}",
        },
    ]);
    let replayed = json!([
        {"type": "function_call", "call_id": "call_a", "name": "get_weather"},
        {"type": "function_call", "call_id": "call_b", "name": "get_time"},
    ]);
    let mut events = json!([]);
    for content in items(&chain(&[streamed, replayed])) {
        extend(&mut events, &flow.emit(content));
    }
    let starts = of_type(&events, "TOOL_CALL_START");
    assert_eq!(each(&starts, "toolCallId"), json!(["call_a", "call_b"]));
    let ids = each(&flow.calls(), "id");
    assert_eq!(ids, json!(["call_a", "call_b"]));
}

#[test]
fn test_reused_provider_call_id_starts_a_new_occurrence() {
    let mut flow = Flow::new();
    let streamed = json!([{
        "type": "function_call",
        "call_id": "call_x",
        "name": "get_weather",
        "arguments": "{\"city\": \"NYC\"}",
    }]);
    for content in items(&streamed) {
        flow.emit(content);
    }
    flow.emit(&function_result("call_x", json!("72F")));
    let second = json!([{
        "type": "function_call",
        "call_id": "call_x",
        "name": "get_weather",
        "arguments": "{\"city\": \"LA\"}",
    }]);
    let mut events = json!([]);
    for content in items(&second) {
        extend(&mut events, &flow.emit(content));
    }
    let starts = of_type(&events, "TOOL_CALL_START");
    assert_eq!(each(&starts, "toolCallId"), json!(["call_x"]));
    assert_eq!(
        last(&flow.calls())["function"]["arguments"],
        "{\"city\": \"LA\"}"
    );
    assert_eq!(flow.open_calls(), json!(["call_x"]));
}
