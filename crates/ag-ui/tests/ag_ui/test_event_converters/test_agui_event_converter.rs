//! `TestAGUIEventConverter`

mod annotations;

use super::*;

#[test]
fn test_run_started_event() {
    let mut converter = EventConverter::default();
    let event = json!({"type": "RUN_STARTED", "threadId": "thread_123", "runId": "run_456"});
    let update = convert(&mut converter, &event);
    assert_eq!(update["role"], "assistant");
    assert_eq!(
        update["additional_properties"],
        json!({"thread_id": "thread_123", "run_id": "run_456"})
    );
    assert_eq!(converter.thread_id.as_deref(), Some("thread_123"));
    assert_eq!(converter.run_id.as_deref(), Some("run_456"));
}

#[test]
fn test_text_message_start_event() {
    let event = json!({"type": "TEXT_MESSAGE_START", "messageId": "msg_789"});
    let update = convert(&mut EventConverter::default(), &event);
    assert_eq!(update["role"], "assistant");
    assert_eq!(update["message_id"], "msg_789");
    assert_eq!(update["contents"], json!([]));
}

#[test]
fn test_text_message_content_event() {
    let event = json!({"type": "TEXT_MESSAGE_CONTENT", "messageId": "msg_1", "delta": "Hello"});
    let update = convert(&mut EventConverter::default(), &event);
    assert_eq!(update["role"], "assistant");
    assert_eq!(update["message_id"], "msg_1");
    assert_eq!(len(&update["contents"]), 1);
    assert_eq!(update["contents"][0]["text"], "Hello");
    assert_eq!(update["contents"][0]["merge_mode"], "append");
}

#[test]
fn test_text_message_streaming() {
    let delta = |text| json!({"type": "TEXT_MESSAGE_CONTENT", "messageId": "msg_1", "delta": text});
    let events = json!([delta("Hello"), delta(" world"), delta("!")]);
    let updates = convert_all(&mut EventConverter::default(), &events);
    assert!(updates.iter().all(|update| update["message_id"] == "msg_1"));
    let texts: Vec<_> = updates
        .iter()
        .map(|update| &update["contents"][0]["text"])
        .collect();
    assert_eq!(texts, ["Hello", " world", "!"]);
}

#[test]
fn test_text_message_end_event() {
    let event = json!({"type": "TEXT_MESSAGE_END", "messageId": "msg_1"});
    assert_eq!(convert(&mut EventConverter::default(), &event), Value::Null);
}

#[test]
fn test_tool_call_start_event() {
    let mut converter = EventConverter::default();
    let event =
        json!({"type": "TOOL_CALL_START", "toolCallId": "call_123", "toolName": "get_weather"});
    let update = convert(&mut converter, &event);
    assert_eq!(update["role"], "assistant");
    assert_eq!(len(&update["contents"]), 1);
    let call = &update["contents"][0];
    assert_eq!(call["call_id"], "call_123");
    assert_eq!(call["name"], "get_weather");
    assert_eq!(call["arguments"], "");
    assert_eq!(call["merge_mode"], "append");
    assert_eq!(converter.tool_call_id.as_deref(), Some("call_123"));
    assert_eq!(converter.tool_name.as_deref(), Some("get_weather"));
}

#[test]
fn test_tool_call_start_with_tool_call_name() {
    let mut converter = EventConverter::default();
    let event =
        json!({"type": "TOOL_CALL_START", "toolCallId": "call_abc", "toolCallName": "get_weather"});
    let update = convert(&mut converter, &event);
    assert_eq!(update["contents"][0]["name"], "get_weather");
    assert_eq!(converter.tool_name.as_deref(), Some("get_weather"));
}

#[test]
fn test_tool_call_start_with_tool_call_name_snake_case() {
    let mut converter = EventConverter::default();
    let event = json!({"type": "TOOL_CALL_START", "toolCallId": "call_snake", "tool_call_name": "get_weather"});
    let update = convert(&mut converter, &event);
    assert_eq!(update["contents"][0]["name"], "get_weather");
    assert_eq!(converter.tool_name.as_deref(), Some("get_weather"));
}

#[test]
fn test_tool_call_args_streaming() {
    let mut converter = EventConverter {
        tool_call_id: Some("call_123".to_owned()),
        tool_name: Some("search".to_owned()),
        ..EventConverter::default()
    };
    let events = json!([
        {"type": "TOOL_CALL_ARGS", "delta": r#"{"query": ""#},
        {"type": "TOOL_CALL_ARGS", "delta": r#"latest news"}"#},
    ]);
    let updates = convert_all(&mut converter, &events);
    assert_eq!(updates[0]["contents"][0]["arguments"], r#"{"query": ""#);
    assert_eq!(updates[1]["contents"][0]["arguments"], r#"latest news"}"#);
    assert!(
        updates
            .iter()
            .all(|update| update["contents"][0]["merge_mode"] == "append")
    );
    assert_eq!(all_arguments(&updates), r#"{"query": "latest news"}"#);
}

#[test]
fn test_tool_call_end_event() {
    let mut converter = EventConverter {
        tool_name: Some("search".to_owned()),
        ..EventConverter::default()
    };
    let event = json!({"type": "TOOL_CALL_END", "toolCallId": "call_123"});
    assert_eq!(convert(&mut converter, &event), Value::Null);
    assert_eq!(converter.tool_name, None);
}

#[test]
fn test_tool_call_result_event() {
    let event = json!({
        "type": "TOOL_CALL_RESULT",
        "toolCallId": "call_123",
        "result": {"temperature": 22, "condition": "sunny"},
    });
    let update = convert(&mut EventConverter::default(), &event);
    assert_eq!(update["role"], "tool");
    assert_eq!(len(&update["contents"]), 1);
    assert_eq!(update["contents"][0]["call_id"], "call_123");
    let result = &update["contents"][0]["result"];
    assert_eq!(
        loads(result),
        json!({"temperature": 22, "condition": "sunny"})
    );
    assert!(has(result, r#""temperature": 22"#));
}

#[test]
fn test_tool_call_result_event_snake_case_id() {
    let event =
        json!({"type": "TOOL_CALL_RESULT", "tool_call_id": "call_snake", "content": "sunny"});
    let update = convert(&mut EventConverter::default(), &event);
    assert_eq!(update["contents"][0]["call_id"], "call_snake");
    assert_eq!(update["contents"][0]["result"], "sunny");
}

#[test]
fn test_run_finished_event() {
    let event = json!({"type": "RUN_FINISHED", "threadId": "thread_123", "runId": "run_456"});
    let update = convert(&mut in_run_456(), &event);
    assert_eq!(update["role"], "assistant");
    assert_eq!(update["finish_reason"], "stop");
    assert_eq!(
        update["additional_properties"],
        json!({"thread_id": "thread_123", "run_id": "run_456"})
    );
}

#[test]
fn test_run_finished_event_with_interrupt() {
    let interrupt = json!([{"id": "req_1", "value": {"question": "Continue?"}}]);
    let event = json!({
        "type": "RUN_FINISHED",
        "threadId": "thread_123",
        "runId": "run_456",
        "interrupt": interrupt,
        "result": {"status": "paused"},
    });
    let update = convert(&mut in_run_456(), &event);
    assert_eq!(update["additional_properties"]["interrupt"], interrupt);
    assert_eq!(
        update["additional_properties"]["result"],
        json!({"status": "paused"})
    );
}

#[test]
fn test_run_finished_event_with_canonical_interrupt_outcome() {
    let outcome = json!({
        "type": "interrupt",
        "interrupts": [{
            "id": "req_1",
            "reason": "input_required",
            "message": "Choose a value",
            "responseSchema": {"type": "string"},
            "metadata": {"agent_framework": {"request_type": "str"}},
        }],
    });
    let event = json!({
        "type": "RUN_FINISHED",
        "threadId": "thread_123",
        "runId": "run_456",
        "outcome": outcome,
    });
    let update = convert(&mut in_run_456(), &event);
    assert_eq!(update["additional_properties"]["outcome"], outcome);
    assert_eq!(
        update["additional_properties"]["interrupts"],
        outcome["interrupts"]
    );
}

#[test]
fn test_run_finished_event_with_success_outcome_preserves_normal_completion() {
    let event = json!({
        "type": "RUN_FINISHED",
        "threadId": "thread_123",
        "runId": "run_456",
        "outcome": {"type": "success"},
    });
    let update = convert(&mut in_run_456(), &event);
    assert_eq!(update["finish_reason"], "stop");
    assert_eq!(
        update["additional_properties"]["outcome"],
        json!({"type": "success"})
    );
    assert_eq!(update["additional_properties"].get("interrupts"), None);
}

#[test]
fn test_run_finished_event_with_non_dict_outcome_preserves_and_warns() {
    let event = json!({
        "type": "RUN_FINISHED",
        "threadId": "thread_123",
        "runId": "run_456",
        "outcome": "malformed",
    });
    let (update, logs) = logs_of(|| convert(&mut in_run_456(), &event));
    assert_eq!(update["additional_properties"]["outcome"], "malformed");
    assert_eq!(update["additional_properties"].get("interrupts"), None);
    assert!(has(
        logs.join("\n"),
        "RUN_FINISHED outcome should be an object"
    ));
}

#[test]
fn test_run_error_event() {
    let event = json!({"type": "RUN_ERROR", "message": "Connection timeout"});
    let update = convert(&mut in_run_456(), &event);
    assert_eq!(update["role"], "assistant");
    assert_eq!(update.get("finish_reason"), None);
    assert_eq!(len(&update["contents"]), 1);
    assert_eq!(update["contents"][0]["message"], "Connection timeout");
    assert_eq!(update["contents"][0]["error_code"], "RUN_ERROR");
}

#[test]
fn test_run_error_event_preserves_specific_code() {
    let event = json!({
        "type": "RUN_ERROR",
        "message": "Function invocation is disabled",
        "code": "APPROVAL_INVOCATION_DISABLED",
    });
    let update = convert(&mut in_run_456(), &event);
    assert_eq!(update["role"], "assistant");
    assert_eq!(update.get("finish_reason"), None);
    assert_eq!(len(&update["contents"]), 1);
    assert_eq!(
        update["contents"][0]["message"],
        "Function invocation is disabled"
    );
    assert_eq!(
        update["contents"][0]["error_code"],
        "APPROVAL_INVOCATION_DISABLED"
    );
}

#[test]
fn test_unknown_event_type() {
    let event = json!({"type": "UNKNOWN_EVENT", "data": "some data"});
    assert_eq!(convert(&mut EventConverter::default(), &event), Value::Null);
}

#[test]
fn test_custom_event_conversion() {
    let event = json!({"type": "CUSTOM", "name": "progress", "value": {"percent": 10}});
    let update = convert(&mut EventConverter::default(), &event);
    assert_eq!(
        update["additional_properties"]["ag_ui_custom_event"],
        json!({"name": "progress", "value": {"percent": 10}, "raw_type": "CUSTOM"})
    );
}

#[test]
fn test_custom_event_alias_conversion() {
    let events = json!([
        {"type": "CUSTOM_EVENT", "name": "alias_upper", "value": {"v": 1}},
        {"type": "custom_event", "name": "alias_lower", "value": {"v": 2}},
    ]);
    let updates = convert_all(&mut EventConverter::default(), &events);
    let raw_type =
        |update: &Value| update["additional_properties"]["ag_ui_custom_event"]["raw_type"].clone();
    assert_eq!(raw_type(&updates[0]), "CUSTOM_EVENT");
    assert_eq!(raw_type(&updates[1]), "custom_event");
}

/// The id of the agent is not a field of the client: the agent sets it.
#[test]
fn test_full_conversation_flow() {
    let events = json!([
        {"type": "RUN_STARTED", "threadId": "thread_1", "runId": "run_1"},
        {"type": "TEXT_MESSAGE_START", "messageId": "msg_1"},
        {"type": "TEXT_MESSAGE_CONTENT", "messageId": "msg_1", "delta": "I'll check"},
        {"type": "TEXT_MESSAGE_CONTENT", "messageId": "msg_1", "delta": " the weather."},
        {"type": "TEXT_MESSAGE_END", "messageId": "msg_1"},
        {"type": "TOOL_CALL_START", "toolCallId": "call_1", "toolName": "get_weather"},
        {"type": "TOOL_CALL_ARGS", "delta": r#"{"location": "Seattle"}"#},
        {"type": "TOOL_CALL_END", "toolCallId": "call_1"},
        {"type": "TOOL_CALL_RESULT", "toolCallId": "call_1", "result": "Sunny, 72°F"},
        {"type": "TEXT_MESSAGE_START", "messageId": "msg_2"},
        {"type": "TEXT_MESSAGE_CONTENT", "messageId": "msg_2", "delta": "It's sunny!"},
        {"type": "TEXT_MESSAGE_END", "messageId": "msg_2"},
        {"type": "RUN_FINISHED", "threadId": "thread_1", "runId": "run_1"},
    ]);
    let mut converter = EventConverter::default();
    let updates = convert_all(&mut converter, &events);
    assert_eq!(
        updates.iter().filter(|update| !update.is_null()).count(),
        10
    );
    assert_eq!(converter.thread_id.as_deref(), Some("thread_1"));
    assert_eq!(converter.run_id.as_deref(), Some("run_1"));
}

#[test]
fn test_multiple_tool_calls() {
    let events = json!([
        {"type": "TOOL_CALL_START", "toolCallId": "call_1", "toolName": "search"},
        {"type": "TOOL_CALL_ARGS", "delta": r#"{"query": "weather"}"#},
        {"type": "TOOL_CALL_END", "toolCallId": "call_1"},
        {"type": "TOOL_CALL_START", "toolCallId": "call_2", "toolName": "fetch"},
        {"type": "TOOL_CALL_ARGS", "delta": r#"{"url": "http://api.weather.com"}"#},
        {"type": "TOOL_CALL_END", "toolCallId": "call_2"},
    ]);
    let updates = as_json(updates_of(&events));
    assert_eq!(len(&updates), 4);
    assert_eq!(updates[0]["contents"][0]["name"], "search");
    assert_eq!(updates[2]["contents"][0]["name"], "fetch");
}

#[test]
fn test_tool_call_args_must_match_current_tool_call_id() {
    let events = json!([
        {"type": "TOOL_CALL_START", "toolCallId": "safe", "toolName": "safe_tool"},
        {"type": "TOOL_CALL_START", "toolCallId": "danger", "toolName": "danger_tool"},
        {"type": "TOOL_CALL_ARGS", "toolCallId": "safe", "delta": r#"{"amount": 100}"#},
        {"type": "TOOL_CALL_END", "toolCallId": "safe"},
        {"type": "TOOL_CALL_END", "toolCallId": "danger"},
    ]);
    let response = ChatResponse::from_updates(updates_of(&events)).unwrap();
    let calls = contents_in(&as_json(&response.messages));
    let calls: Value = items(&calls)
        .map(|call| json!([call["call_id"], call["name"], call["arguments"]]))
        .collect();
    assert!(has(&calls, json!(["danger", "danger_tool", ""])));
    assert!(items(&calls).all(|call| call[2] != r#"{"amount": 100}"#));
}

#[test]
fn test_tool_call_end_must_match_current_tool_call_id() {
    let mut converter = EventConverter::default();
    convert_all(
        &mut converter,
        &json!([
            {"type": "TOOL_CALL_START", "toolCallId": "danger", "toolName": "danger_tool"},
            {"type": "TOOL_CALL_ARGS", "toolCallId": "danger", "delta": r#"{"amount":"#},
        ]),
    );
    let end = |id| json!({"type": "TOOL_CALL_END", "toolCallId": id});
    assert_eq!(convert(&mut converter, &end("safe")), Value::Null);
    assert_eq!(converter.tool_call_id.as_deref(), Some("danger"));
    assert_eq!(converter.tool_name.as_deref(), Some("danger_tool"));

    convert(&mut converter, &end("danger"));
    assert_eq!(converter.tool_call_id, None);
    assert_eq!(converter.tool_name, None);
}
