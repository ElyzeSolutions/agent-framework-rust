use super::super::support::*;

/// `_snapshot_kinds`: what each message is, and the message.
fn snapshot_kinds(event: &Value) -> Value {
    let kind = |message: &Value| match message["role"].as_str().unwrap() {
        "assistant" if message.get("toolCalls").is_some() => "tool_calls",
        "assistant" => "text",
        "tool" => "result",
        other => other.to_owned().leak(),
    };
    items(&event["messages"])
        .map(|message| json!([kind(message), message]))
        .collect()
}

#[test]
fn test_snapshot_places_lead_in_text_before_tool_calls() {
    let mut flow = Flow::new();
    flow.emit(&json!({"type": "text", "text": "Let me research the docs first."}));
    flow.emit(&json!({
        "type": "function_call",
        "call_id": "call_1",
        "name": "docs_fetch",
        "arguments": "{}",
    }));
    let event = flow.snapshot(&json!([]));
    let kinds = snapshot_kinds(&event);
    assert_eq!(each_at(&kinds, 0), json!(["text", "tool_calls"]));
    assert_eq!(kinds[0][1]["content"], "Let me research the docs first.");
    assert_eq!(kinds[0][1]["id"], flow.message_id());
    assert_eq!(kinds[1][1]["toolCalls"][0]["id"], "call_1");
}

#[test]
fn test_snapshot_preserves_stream_order_around_tool_results() {
    let mut flow = Flow::new();
    flow.emit(&json!({"type": "text", "text": "First, the plan."}));
    flow.emit(&json!({
        "type": "function_call",
        "call_id": "call_1",
        "name": "docs_fetch",
        "arguments": "{}",
    }));
    flow.emit(&function_result("call_1", json!("done")));
    flow.emit(&json!({"type": "text", "text": "And the summary."}));
    let event = flow.snapshot(&json!([]));
    let kinds = snapshot_kinds(&event);
    assert_eq!(
        each_at(&kinds, 0),
        json!(["text", "tool_calls", "result", "text"])
    );
    assert_eq!(kinds[0][1]["content"], "First, the plan.");
    assert_eq!(kinds[2][1]["toolCallId"], "call_1");
    assert_eq!(kinds[3][1]["content"], "And the summary.");
    assert_ne!(kinds[3][1]["id"], kinds[0][1]["id"]);
}

#[test]
fn test_snapshot_reuses_streamed_tool_message_id_after_text() {
    let mut flow = Flow::new();
    flow.emit(&json!({"type": "text", "text": "First, the plan."}));
    let tool_events = flow.emit(&json!({
        "type": "function_call",
        "call_id": "call_1",
        "name": "docs_fetch",
        "arguments": "{}",
    }));
    let tool_start = items(&tool_events)
        .find(|event| event["type"] == "TOOL_CALL_START")
        .unwrap();
    flow.emit(&function_result("call_1", json!("done")));
    flow.emit(&json!({"type": "text", "text": "And the summary."}));
    let event = flow.snapshot(&json!([]));
    let kinds = snapshot_kinds(&event);
    assert_eq!(
        each_at(&kinds, 0),
        json!(["text", "tool_calls", "result", "text"])
    );
    assert!(!tool_start["parentMessageId"].is_null());
    assert_eq!(kinds[1][1]["id"], tool_start["parentMessageId"]);
    assert_ne!(kinds[1][1]["id"], kinds[0][1]["id"]);
}

#[test]
fn test_snapshot_tool_only_message_reuses_stream_message_id() {
    let mut flow = Flow::new();
    let id = flow.open_message();
    flow.emit(&json!({
        "type": "function_call",
        "call_id": "call_1",
        "name": "docs_fetch",
        "arguments": "{}",
    }));
    let event = flow.snapshot(&json!([]));
    let kinds = snapshot_kinds(&event);
    assert_eq!(each_at(&kinds, 0), json!(["tool_calls"]));
    assert_eq!(kinds[0][1]["id"], id);
}

#[test]
fn test_snapshot_tool_only_segments_get_unique_ids_across_reasoning() {
    let mut flow = Flow::new();
    let id = flow.open_message();
    let first_events = flow.emit(&json!({
        "type": "function_call",
        "call_id": "call_1",
        "name": "first_tool",
        "arguments": "{}",
    }));
    flow.emit(&json!({"type": "text_reasoning", "text": "Thinking between calls."}));
    let second_events = flow.emit(&json!({
        "type": "function_call",
        "call_id": "call_2",
        "name": "second_tool",
        "arguments": "{}",
    }));
    let snapshot = flow.snapshot(&json!([]));
    let kinds = snapshot_kinds(&snapshot);
    let tool_messages = json!([kinds[0][1], kinds[2][1]]);
    let first_start = items(&first_events)
        .find(|event| event["type"] == "TOOL_CALL_START")
        .unwrap();
    let second_start = items(&second_events)
        .find(|event| event["type"] == "TOOL_CALL_START")
        .unwrap();
    assert_eq!(
        each(&tool_messages, "id"),
        json!([id, second_start["parentMessageId"]])
    );
    assert_eq!(first_start["parentMessageId"], id);
    assert_ne!(
        second_start["parentMessageId"],
        first_start["parentMessageId"]
    );
}

#[test]
fn test_snapshot_keeps_reasoning_in_emission_order() {
    let mut flow = Flow::new();
    flow.emit(&json!({"type": "text_reasoning", "text": "thinking out loud"}));
    flow.emit(&json!({"type": "text", "text": "Answer incoming."}));
    flow.emit(&json!({
        "type": "function_call",
        "call_id": "call_1",
        "name": "docs_fetch",
        "arguments": "{}",
    }));
    let event = flow.snapshot(&json!([]));
    let kinds = snapshot_kinds(&event);
    assert_eq!(
        each_at(&kinds, 0),
        json!(["reasoning", "text", "tool_calls"])
    );
}

#[test]
fn test_snapshot_includes_text_when_message_preopened_by_tool_only_path() {
    let mut flow = Flow::new();
    let id = flow.open_message();
    flow.emit(&json!({
        "type": "function_call",
        "call_id": "call_1",
        "name": "docs_fetch",
        "arguments": "{}",
    }));
    let text_events = flow.emit(&json!({"type": "text", "text": "Let me check the docs."}));
    let event = flow.snapshot(&json!([]));
    let kinds = snapshot_kinds(&event);
    assert_eq!(each_at(&kinds, 0), json!(["tool_calls", "text"]));
    assert_eq!(kinds[1][1]["content"], "Let me check the docs.");
    assert_eq!(kinds[0][1]["id"], id);
    assert_ne!(kinds[1][1]["id"], kinds[0][1]["id"]);
    assert_eq!(set(&each(&each_at(&kinds, 1), "id")).len(), len(&kinds));
    assert_eq!(text_events[0]["type"], "TEXT_MESSAGE_END");
    assert_eq!(text_events[1]["type"], "TEXT_MESSAGE_START");
    assert_eq!(text_events[0]["messageId"], id);
    assert_eq!(text_events[1]["messageId"], kinds[1][1]["id"]);
}

#[test]
fn test_snapshot_separates_calls_across_results() {
    let mut flow = Flow::new();
    flow.emit(
        &json!({"type": "function_call", "call_id": "call_a", "name": "tool_a", "arguments": "{}"}),
    );
    flow.emit(&function_result("call_a", json!("a done")));
    flow.emit(
        &json!({"type": "function_call", "call_id": "call_b", "name": "tool_b", "arguments": "{}"}),
    );
    flow.emit(&function_result("call_b", json!("b done")));
    let event = flow.snapshot(&json!([]));
    let kinds = snapshot_kinds(&event);
    assert_eq!(
        each_at(&kinds, 0),
        json!(["tool_calls", "result", "tool_calls", "result"])
    );
    assert_eq!(kinds[0][1]["toolCalls"][0]["id"], "call_a");
    assert_eq!(kinds[1][1]["toolCallId"], "call_a");
    assert_eq!(kinds[2][1]["toolCalls"][0]["id"], "call_b");
    assert_eq!(kinds[3][1]["toolCallId"], "call_b");
}

mod test_build_messages_snapshot {
    use super::*;

    #[test]
    fn test_tool_calls_and_text_are_separate_messages() {
        let mut flow = Flow::new();
        flow.open_message();
        flow.emit(&json!({"type": "function_call", "call_id": "call_1", "name": "get_weather", "arguments": "{\"city\": \"NYC\"}"}));
        flow.emit(&function_result("call_1", json!("{\"temp\": 72}")));
        flow.emit(&json!({"type": "text", "text": "Here is the weather information."}));
        let result = flow.snapshot(&json!([]));
        assert_eq!(len(&result["messages"]), 3);
        let assistant_tool_msg = &result["messages"][0];
        assert_eq!(assistant_tool_msg["role"], "assistant");
        assert!(!assistant_tool_msg["toolCalls"].is_null());
        assert_eq!(len(&assistant_tool_msg["toolCalls"]), 1);
        assert!(assistant_tool_msg["content"].is_null());
        let tool_result_msg = &result["messages"][1];
        assert_eq!(tool_result_msg["role"], "tool");
        let assistant_text_msg = &result["messages"][2];
        assert_eq!(assistant_text_msg["role"], "assistant");
        assert_eq!(
            assistant_text_msg["content"],
            "Here is the weather information."
        );
        assert!(assistant_text_msg["toolCalls"].is_null());
        assert_ne!(assistant_text_msg["id"], assistant_tool_msg["id"]);
    }

    #[test]
    fn test_tool_calls_and_text_preserve_streamed_text_message_id() {
        let mut flow = Flow::new();
        flow.open_message();
        flow.emit(&json!({"type": "function_call", "call_id": "call_1", "name": "get_weather", "arguments": "{\"city\": \"NYC\"}"}));
        flow.emit(&function_result("call_1", json!("{\"temp\": 72}")));
        flow.emit(&json!({"type": "text", "text": "Here is the weather information."}));
        let result = flow.snapshot(&json!([]));
        let assistant_tool_msg = &result["messages"][0];
        let assistant_text_msg = &result["messages"][2];
        assert_eq!(assistant_text_msg["id"], flow.message_id());
        assert_ne!(assistant_tool_msg["id"], flow.message_id());
    }

    #[test]
    fn test_only_tool_calls_no_text() {
        let mut flow = Flow::new();
        flow.open_message();
        flow.open("call_1", "get_weather");
        let result = flow.snapshot(&json!([]));
        assert_eq!(len(&result["messages"]), 1);
        assert_eq!(result["messages"][0]["role"], "assistant");
        assert!(!result["messages"][0]["toolCalls"].is_null());
        assert!(result["messages"][0]["content"].is_null());
    }

    #[test]
    fn test_only_text_no_tool_calls() {
        let mut flow = Flow::new();
        flow.emit(&json!({"type": "text", "text": "Hello world"}));
        let result = flow.snapshot(&json!([]));
        assert_eq!(len(&result["messages"]), 1);
        assert_eq!(result["messages"][0]["role"], "assistant");
        assert_eq!(result["messages"][0]["content"], "Hello world");
        assert!(result["messages"][0]["toolCalls"].is_null());
        assert_eq!(result["messages"][0]["id"], flow.message_id());
    }

    #[test]
    fn test_preserves_snapshot_messages() {
        let flow = Flow::new();
        let existing_messages = json!([
            {"id": "user-1", "role": "user", "content": "Hello"},
            {"id": "assist-1", "role": "assistant", "content": "Hi there"},
        ]);
        let result = flow.snapshot(&existing_messages);
        assert_eq!(len(&result["messages"]), 2);
        assert_eq!(result["messages"][0]["id"], "user-1");
        assert_eq!(result["messages"][1]["id"], "assist-1");
    }
}
