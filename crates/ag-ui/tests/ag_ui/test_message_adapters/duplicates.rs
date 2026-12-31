use super::*;

#[test]
fn test_deduplicate_tool_results() {
    let msg1 = json!({"role": "tool", "contents": [function_result("c1", json!("first"))]});
    let msg2 = json!({"role": "tool", "contents": [function_result("c1", json!("second"))]});
    let result = without_repeats(&json!([msg1, msg2]));
    assert_eq!(len(&result), 1);
}

#[test]
fn test_deduplicate_keeps_one_tool_result_per_reused_call_id_occurrence() {
    let assistant_msg = json!({
        "role": "assistant",
        "contents": (0..3).map(|n| json!({
            "type": "function_call",
            "call_id": "shared",
            "name": format!("tool_{n}"),
            "arguments": "{}",
        })).collect::<Value>(),
    });
    let tool_msgs = (0..3).map(|n| json!({"role": "tool", "contents": [function_result("shared", format!("result-{n}"))]})).collect::<Value>();
    let replayed =
        json!({"role": "tool", "contents": [function_result("shared", json!("result-0"))]});
    let result = without_repeats(&chain(&[
        json!([assistant_msg]),
        tool_msgs,
        json!([replayed]),
    ]));
    assert_eq!(
        items(&result)
            .flat_map(|msg| items(&msg["contents"])
                .filter(|content| content["type"] == "function_result"))
            .map(|content| content["result"].clone())
            .collect::<Value>(),
        json!(["result-0", "result-1", "result-2"])
    );
}

#[test]
fn test_deduplicate_keeps_later_turn_reusing_call_id() {
    fn call(message_id: &str) -> Value {
        json!({
            "role": "assistant",
            "contents": [{"type": "function_call", "call_id": "reused", "name": "lookup", "arguments": "{}"}],
            "message_id": message_id,
        })
    }
    fn result(message_id: &str, value: &str) -> Value {
        json!({
            "role": "tool",
            "contents": [function_result("reused", value)],
            "message_id": message_id,
        })
    }
    let messages = json!([
        {
            "role": "user",
            "contents": [{"type": "text", "text": "First"}],
            "message_id": "user-1",
        },
        call("call-1"),
        result("result-1", "first"),
        {
            "role": "user",
            "contents": [{"type": "text", "text": "Second"}],
            "message_id": "user-2",
        },
        call("call-2"),
        result("result-2", "second"),
        call("call-2"),
        result("result-2-replayed", "second"),
    ]);
    let deduplicated = without_repeats(&messages);
    assert_eq!(
        items(&deduplicated)
            .map(|msg| msg["message_id"].clone())
            .collect::<Value>(),
        json!([
            "user-1", "call-1", "result-1", "user-2", "call-2", "result-2"
        ])
    );
}

#[test]
fn test_deduplicate_assistant_tool_calls() {
    let msg1 = json!({
        "role": "assistant",
        "contents": [{"type": "function_call", "call_id": "c1", "name": "fn", "arguments": "{}"}],
    });
    let msg2 = json!({
        "role": "assistant",
        "contents": [{"type": "function_call", "call_id": "c1", "name": "fn", "arguments": "{}"}],
    });
    let result = without_repeats(&json!([msg1, msg2]));
    assert_eq!(len(&result), 1);
}

#[test]
fn test_deduplicate_by_message_id() {
    let mut msg1 = json!({"role": "user", "contents": [{"type": "text", "text": "Hello"}]});
    msg1["message_id"] = json!("msg-1");
    let mut msg2 = json!({"role": "user", "contents": [{"type": "text", "text": "Hello"}]});
    msg2["message_id"] = json!("msg-1");
    let result = without_repeats(&json!([msg1, msg2]));
    assert_eq!(len(&result), 1);
    assert_eq!(result, complete(&json!([msg1])));
}

#[test]
fn test_deduplicate_preserves_repeated_confirmations_with_distinct_ids() {
    let mut assistant =
        json!({"role": "assistant", "contents": [{"type": "text", "text": "Are you sure?"}]});
    assistant["message_id"] = json!("msg-1");
    let mut confirm1 = json!({"role": "user", "contents": [{"type": "text", "text": "yes"}]});
    confirm1["message_id"] = json!("msg-2");
    let mut confirm2 = json!({"role": "user", "contents": [{"type": "text", "text": "yes"}]});
    confirm2["message_id"] = json!("msg-3");
    let result = without_repeats(&json!([confirm1, assistant, confirm2]));
    assert_eq!(result, complete(&json!([confirm1, assistant, confirm2])));
}

#[test]
fn test_deduplicate_preserves_repeated_system_messages_with_distinct_ids() {
    let mut sys1 = json!({
        "role": "system",
        "contents": [{"type": "text", "text": "You are a helpful assistant."}],
    });
    sys1["message_id"] = json!("msg-1");
    let mut user_msg = json!({"role": "user", "contents": [{"type": "text", "text": "Hi"}]});
    user_msg["message_id"] = json!("msg-2");
    let mut sys2 = json!({
        "role": "system",
        "contents": [{"type": "text", "text": "You are a helpful assistant."}],
    });
    sys2["message_id"] = json!("msg-3");
    let result = without_repeats(&json!([sys1, user_msg, sys2]));
    assert_eq!(result, complete(&json!([sys1, user_msg, sys2])));
}

#[test]
fn test_deduplicate_skips_replayed_system_messages_with_same_id() {
    let mut msgs = json!([]);
    for _ in 0..3 {
        let mut m = json!({
            "role": "system",
            "contents": [{"type": "text", "text": "You are a helpful assistant."}],
        });
        m["message_id"] = json!("msg-1");
        push(&mut msgs, m.clone());
    }
    let result = without_repeats(&msgs);
    assert_eq!(len(&result), 1);
}

#[test]
fn test_deduplicate_without_message_id_uses_content_hash() {
    let msg1 = json!({"role": "user", "contents": [{"type": "text", "text": "Hello"}]});
    let msg2 = json!({"role": "user", "contents": [{"type": "text", "text": "Hello"}]});
    let result = without_repeats(&json!([msg1, msg2]));
    assert_eq!(result, complete(&json!([msg1])));
}

#[test]
fn test_deduplicate_without_message_id_preserves_different_content() {
    let msg1 = json!({"role": "user", "contents": [{"type": "text", "text": "Hello"}]});
    let msg2 = json!({"role": "user", "contents": [{"type": "text", "text": "World"}]});
    let result = without_repeats(&json!([msg1, msg2]));
    assert_eq!(result, complete(&json!([msg1, msg2])));
}

#[test]
fn test_deduplicate_handles_none_contents() {
    let msg1 = json!({"role": "user", "contents": []});
    let msg2 = json!({"role": "assistant", "contents": [{"type": "text", "text": "Hello"}]});
    let msg3 = json!({"role": "user", "contents": []});
    let result = without_repeats(&json!([msg1, msg2, msg3]));
    assert_eq!(result, complete(&json!([msg1, msg2])));
}

#[test]
fn test_deduplicate_mixed_id_and_no_id() {
    let mut msg1 = json!({"role": "user", "contents": [{"type": "text", "text": "Hello"}]});
    msg1["message_id"] = json!("msg-1");
    let msg2 = json!({"role": "user", "contents": [{"type": "text", "text": "Hello"}]});
    let mut msg3 = json!({"role": "user", "contents": [{"type": "text", "text": "Hello"}]});
    msg3["message_id"] = json!("msg-1");
    let result = without_repeats(&json!([msg1, msg2, msg3]));
    assert_eq!(len(&result), 2);
    assert_eq!(result, complete(&json!([msg1, msg2])));
}

#[test]
fn test_deduplicate_replaces_empty_tool_result() {
    let msg1 = json!({"role": "tool", "contents": [function_result("c1", json!(""))]});
    let msg2 = json!({"role": "tool", "contents": [function_result("c1", json!("actual result"))]});
    let result = without_repeats(&json!([msg1, msg2]));
    assert_eq!(len(&result), 1);
    assert_eq!(result[0]["contents"][0]["result"], "actual result");
}

#[test]
fn test_deduplicate_empty_string_message_id_falls_back_to_content_hash() {
    let mut msg1 = json!({"role": "user", "contents": [{"type": "text", "text": "Hello"}]});
    msg1["message_id"] = json!("");
    let mut msg2 = json!({"role": "user", "contents": [{"type": "text", "text": "World"}]});
    msg2["message_id"] = json!("");
    let result = without_repeats(&json!([msg1, msg2]));
    assert_eq!(result, complete(&json!([msg1, msg2])));
}

#[test]
fn test_deduplicate_empty_string_message_id_deduplicates_same_content() {
    let mut msg1 = json!({"role": "user", "contents": [{"type": "text", "text": "Hello"}]});
    msg1["message_id"] = json!("");
    let mut msg2 = json!({"role": "user", "contents": [{"type": "text", "text": "Hello"}]});
    msg2["message_id"] = json!("");
    let result = without_repeats(&json!([msg1, msg2]));
    assert_eq!(result, complete(&json!([msg1])));
}
