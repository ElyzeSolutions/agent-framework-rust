use super::*;

#[test]
fn test_agent_framework_to_agui_parallel_function_results_not_collapsed() {
    let msg = json!({
        "role": "tool",
        "contents": [
            function_result("call_a", json!("result-a")),
            function_result("call_b", json!("result-b")),
            function_result("call_c", json!("result-c")),
        ],
        "message_id": "tool-batch-1",
    });
    let messages = write(&json!([msg]));
    let tool_msgs = items(&messages)
        .filter(|m| m["role"] == "tool")
        .cloned()
        .collect::<Value>();
    assert_eq!(len(&tool_msgs), 3);
    assert_eq!(
        items(&tool_msgs)
            .map(|m| m["toolCallId"].clone())
            .collect::<Value>(),
        json!(["call_a", "call_b", "call_c"])
    );
    assert_eq!(
        items(&tool_msgs)
            .map(|m| m["content"].clone())
            .collect::<Value>(),
        json!(["result-a", "result-b", "result-c"])
    );
    assert_eq!(
        len(&json!(set(&items(&tool_msgs)
            .map(|m| m["id"].clone())
            .collect::<Value>()))),
        3
    );
    assert_eq!(tool_msgs[0]["id"], "tool-batch-1");
}

#[test]
fn test_agent_framework_to_agui_parallel_function_results_none_result() {
    let msg = json!({
        "role": "tool",
        "contents": [function_result("call_a", json!("result-a")), function_result("call_b", json!(null))],
        "message_id": "tool-batch-2",
    });
    let messages = write(&json!([msg]));
    let tool_msgs = items(&messages)
        .filter(|m| m["role"] == "tool")
        .cloned()
        .collect::<Value>();
    assert_eq!(len(&tool_msgs), 2);
    assert_eq!(tool_msgs[1]["toolCallId"], "call_b");
    assert_eq!(tool_msgs[1]["content"], "");
}

#[test]
fn test_agent_framework_to_agui_function_result_with_text_preserves_both() {
    let msg = json!({
        "role": "assistant",
        "contents": [
            function_result("weather-call", json!("Sunny in Seattle")),
            {"type": "text", "text": "The weather is sunny."},
        ],
        "message_id": "mixed-1",
    });
    let messages = write(&json!([msg]));
    assert_eq!(len(&messages), 2);
    let tool_msg = &messages[0];
    let text_msg = &messages[1];
    assert_eq!(tool_msg["role"], "tool");
    assert_eq!(tool_msg["toolCallId"], "weather-call");
    assert_eq!(tool_msg["content"], "Sunny in Seattle");
    assert_eq!(text_msg["role"], "assistant");
    assert_eq!(text_msg["content"], "The weather is sunny.");
    assert_ne!(text_msg["id"], tool_msg["id"]);
}

#[test]
fn test_agent_framework_to_agui_function_call_precedes_its_result() {
    let msg = json!({
        "role": "assistant",
        "contents": [
            {
                "type": "function_call",
                "call_id": "call_a",
                "name": "get_weather",
                "arguments": {"city": "Seattle"},
            },
            function_result("call_a", json!("Sunny")),
        ],
        "message_id": "mixed-order-1",
    });
    let messages = write(&json!([msg]));
    assert_eq!(len(&messages), 2);
    let assistant_msg = &messages[0];
    let tool_msg = &messages[1];
    assert_eq!(assistant_msg["role"], "assistant");
    assert_eq!(
        items(&assistant_msg["tool_calls"])
            .map(|tc| tc["id"].clone())
            .collect::<Value>(),
        json!(["call_a"])
    );
    assert_eq!(tool_msg["role"], "tool");
    assert_eq!(tool_msg["toolCallId"], "call_a");
    assert_eq!(tool_msg["content"], "Sunny");
    assert_eq!(assistant_msg["id"], "mixed-order-1");
    assert_ne!(tool_msg["id"], assistant_msg["id"]);
}

#[test]
fn test_agent_framework_to_agui_call_result_text_order_preserved() {
    let msg = json!({
        "role": "assistant",
        "contents": [
            {
                "type": "function_call",
                "call_id": "call_a",
                "name": "get_weather",
                "arguments": "{}",
            },
            function_result("call_a", json!("Sunny")),
            {"type": "text", "text": "It is sunny."},
        ],
        "message_id": "mixed-order-2",
    });
    let messages = write(&json!([msg]));
    assert_eq!(
        items(&messages)
            .map(|m| m["role"].clone())
            .collect::<Value>(),
        json!(["assistant", "tool", "assistant"])
    );
    assert_eq!(messages[0]["tool_calls"][0]["id"], "call_a");
    assert_eq!(messages[1]["toolCallId"], "call_a");
    assert_eq!(messages[2]["content"], "It is sunny.");
    assert_eq!(messages[0]["id"], "mixed-order-2");
    assert_eq!(
        len(&json!(set(&items(&messages)
            .map(|m| m["id"].clone())
            .collect::<Value>()))),
        3
    );
}

#[test]
fn test_agent_framework_to_agui_text_before_result_deferred_after_result() {
    let msg = json!({
        "role": "assistant",
        "contents": [
            {"type": "text", "text": "Here is the weather."},
            function_result("weather-call", json!("Sunny")),
        ],
        "message_id": "mixed-text-first",
    });
    let messages = write(&json!([msg]));
    assert_eq!(len(&messages), 2);
    let tool_msg = &messages[0];
    let text_msg = &messages[1];
    assert_eq!(tool_msg["role"], "tool");
    assert_eq!(tool_msg["toolCallId"], "weather-call");
    assert_eq!(text_msg["role"], "assistant");
    assert!(!has(&text_msg, "tool_calls"));
    assert_eq!(text_msg["content"], "Here is the weather.");
}

#[test]
fn test_agent_framework_to_agui_text_before_result_round_trips_without_dropping() {
    let framework_messages = json!([
        {
            "role": "assistant",
            "contents": [{
                "type": "function_call",
                "call_id": "call_a",
                "name": "get_weather",
                "arguments": "{}",
            }],
            "message_id": "m1",
        },
        {
            "role": "assistant",
            "contents": [
                {"type": "text", "text": "Let me check the weather."},
                function_result("call_a", json!("Sunny")),
            ],
            "message_id": "m2",
        },
    ]);
    let agui_messages = write(&framework_messages);
    assert_eq!(
        items(&agui_messages)
            .map(|m| m["role"].clone())
            .collect::<Value>(),
        json!(["assistant", "tool", "assistant"])
    );
    assert_eq!(agui_messages[0]["tool_calls"][0]["id"], "call_a");
    assert_eq!(agui_messages[1]["toolCallId"], "call_a");
    let surviving_result_ids = answered_calls(&agui_messages);
    assert!(surviving_result_ids.contains(&"call_a".to_owned()));
}

#[test]
fn test_agent_framework_to_agui_interleaved_parallel_batch_order_preserved() {
    let msg = json!({
        "role": "assistant",
        "contents": [
            {"type": "function_call", "call_id": "call_a", "name": "fa", "arguments": "{}"},
            {"type": "function_call", "call_id": "call_b", "name": "fb", "arguments": "{}"},
            function_result("call_a", json!("ra")),
            {"type": "function_call", "call_id": "call_c", "name": "fc", "arguments": "{}"},
            function_result("call_b", json!("rb")),
            function_result("call_c", json!("rc")),
        ],
        "message_id": "interleaved-1",
    });
    let messages = write(&json!([msg]));
    assert_eq!(
        items(&messages)
            .map(|m| m["role"].clone())
            .collect::<Value>(),
        json!(["assistant", "tool", "tool", "assistant", "tool"])
    );
    assert_eq!(
        items(&messages[0]["tool_calls"])
            .map(|tc| tc["id"].clone())
            .collect::<Value>(),
        json!(["call_a", "call_b"])
    );
    assert_eq!(messages[1]["toolCallId"], "call_a");
    assert_eq!(messages[2]["toolCallId"], "call_b");
    assert_eq!(
        items(&messages[3]["tool_calls"])
            .map(|tc| tc["id"].clone())
            .collect::<Value>(),
        json!(["call_c"])
    );
    assert_eq!(messages[4]["toolCallId"], "call_c");
    assert_eq!(messages[0]["id"], "interleaved-1");
    assert_eq!(
        len(&json!(set(&items(&messages)
            .map(|m| m["id"].clone())
            .collect::<Value>()))),
        len(&messages)
    );
}

#[test]
fn test_agent_framework_to_agui_interleaved_batch_round_trips_without_dropping() {
    let msg = json!({
        "role": "assistant",
        "contents": [
            {"type": "function_call", "call_id": "call_a", "name": "fa", "arguments": "{}"},
            {"type": "function_call", "call_id": "call_b", "name": "fb", "arguments": "{}"},
            function_result("call_a", json!("ra")),
            {"type": "function_call", "call_id": "call_c", "name": "fc", "arguments": "{}"},
            function_result("call_b", json!("rb")),
            function_result("call_c", json!("rc")),
        ],
        "message_id": "interleaved-2",
    });
    let agui_messages = write(&json!([msg]));
    let surviving_result_ids = answered_calls(&agui_messages);
    assert_eq!(surviving_result_ids, ["call_a", "call_b", "call_c"]);
}

#[test]
fn test_agent_framework_to_agui_pending_call_carries_across_messages() {
    let framework_messages = json!([
        {
            "role": "assistant",
            "contents": [{"type": "function_call", "call_id": "call_a", "name": "fa", "arguments": "{}"}],
            "message_id": "m1",
        },
        {
            "role": "assistant",
            "contents": [
                {"type": "function_call", "call_id": "call_c", "name": "fc", "arguments": "{}"},
                function_result("call_a", json!("ra")),
                function_result("call_c", json!("rc")),
            ],
            "message_id": "m2",
        },
    ]);
    let agui_messages = write(&framework_messages);
    assert_eq!(
        items(&agui_messages)
            .map(|m| m["role"].clone())
            .collect::<Value>(),
        json!(["assistant", "tool", "assistant", "tool"])
    );
    assert_eq!(
        items(&agui_messages[0]["tool_calls"])
            .map(|tc| tc["id"].clone())
            .collect::<Value>(),
        json!(["call_a"])
    );
    assert_eq!(agui_messages[1]["toolCallId"], "call_a");
    assert_eq!(
        items(&agui_messages[2]["tool_calls"])
            .map(|tc| tc["id"].clone())
            .collect::<Value>(),
        json!(["call_c"])
    );
    assert_eq!(agui_messages[3]["toolCallId"], "call_c");
    let surviving_result_ids = answered_calls(&agui_messages);
    assert_eq!(surviving_result_ids, ["call_a", "call_c"]);
}

#[test]
fn test_agent_framework_to_agui_result_for_buffered_call_waits_for_its_call() {
    let msg = json!({
        "role": "assistant",
        "contents": [
            {"type": "function_call", "call_id": "call_a", "name": "fa", "arguments": "{}"},
            {"type": "function_call", "call_id": "call_b", "name": "fb", "arguments": "{}"},
            function_result("call_a", json!("ra")),
            {"type": "function_call", "call_id": "call_c", "name": "fc", "arguments": "{}"},
            function_result("call_c", json!("rc")),
            function_result("call_b", json!("rb")),
        ],
        "message_id": "out-of-order-1",
    });
    let agui_messages = write(&json!([msg]));
    check_order(&agui_messages);
    let surviving_result_ids = answered_calls(&agui_messages);
    assert_eq!(surviving_result_ids, ["call_a", "call_b", "call_c"]);
}

#[test]
fn test_agent_framework_to_agui_no_interleaving_drops_a_result() {
    for call_ids in [vec!["call_a", "call_b"], vec!["call_a", "call_b", "call_c"]] {
        let orders = orders_of(&call_ids);
        assert!(orders.len() >= 6);
        for contents in orders {
            let single = json!([{"role": "assistant", "contents": contents, "message_id": "m1"}]);
            let (first, rest) = contents.split_at(1);
            let split = json!([
                {"role": "assistant", "contents": first, "message_id": "m1"},
                {"role": "assistant", "contents": rest, "message_id": "m2"},
            ]);
            for messages in [single, split] {
                let written = write(&messages);
                check_order(&written);
                assert_eq!(answered_calls(&written), call_ids);
            }
        }
    }
}

/// All orders of these calls and their results in which each call comes before its result.
fn orders_of(call_ids: &[&str]) -> Vec<Vec<Value>> {
    fn grow(
        call_ids: &[&str],
        state: &mut Vec<u8>,
        order: &mut Vec<Value>,
        all: &mut Vec<Vec<Value>>,
    ) {
        if order.len() == call_ids.len() * 2 {
            all.push(order.clone());
        }
        for (index, call_id) in call_ids.iter().enumerate() {
            order.push(match state[index] {
                0 => json!({"type": "function_call", "call_id": call_id, "name": "f", "arguments": "{}"}),
                1 => function_result(*call_id, format!("r-{call_id}")),
                _ => continue,
            });
            state[index] += 1;
            grow(call_ids, state, order, all);
            state[index] -= 1;
            order.pop();
        }
    }
    let mut all = Vec::new();
    grow(
        call_ids,
        &mut vec![0; call_ids.len()],
        &mut Vec::new(),
        &mut all,
    );
    all
}

/// Each result must follow a message that has its call.
fn check_order(messages: &Value) {
    let mut declared = Vec::new();
    for message in items(messages) {
        if message["role"] == "assistant" {
            declared.extend(items(&message["tool_calls"]).map(|call| call["id"].clone()));
        } else if message["role"] == "tool" {
            let id = &message["toolCallId"];
            assert!(declared.contains(id), "{id} came before its call");
        }
    }
}

/// The calls that still have a result when the server reads the messages again.
fn answered_calls(messages: &Value) -> Vec<String> {
    let read = read_repaired(messages);
    let contents = items(&read).flat_map(|message| items(&message["contents"]));
    let results = contents.filter(|content| content["type"] == "function_result");
    let mut ids: Vec<_> = results.map(|result| text(&result["call_id"])).collect();
    ids.sort();
    ids.dedup();
    ids
}
