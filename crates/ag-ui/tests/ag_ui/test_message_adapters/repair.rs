use super::*;

#[test]
fn test_sanitize_multiple_approvals_and_logic() {
    let assistant_msg = json!({
        "role": "assistant",
        "contents": [
            {"type": "function_call", "call_id": "c1", "name": "tool_a", "arguments": "{}"},
            {
                "type": "function_call",
                "call_id": "c2",
                "name": "confirm_changes",
                "arguments": "{\"function_call_id\":\"c1\"}",
            },
        ],
    });
    let user_msg = json!({
        "role": "user",
        "contents": [
            {
                "type": "function_approval_response",
                "approved": true,
                "id": "a1",
                "function_call": {"type": "function_call", "call_id": "c1", "name": "tool_a", "arguments": "{}"},
            },
            {
                "type": "function_approval_response",
                "approved": false,
                "id": "a2",
                "function_call": {"type": "function_call", "call_id": "c1", "name": "tool_a", "arguments": "{}"},
            },
        ],
    });
    let result = repair(&json!([assistant_msg, user_msg]));
    assert!(items(&result).any(|msg| msg["role"] == "user"));
}

#[test]
fn test_sanitize_pending_tool_skip_on_user_followup() {
    let assistant_msg = json!({
        "role": "assistant",
        "contents": [{"type": "function_call", "call_id": "c1", "name": "get_weather", "arguments": "{}"}],
    });
    let user_msg =
        json!({"role": "user", "contents": [{"type": "text", "text": "Actually, never mind"}]});
    let result = repair(&json!([assistant_msg, user_msg]));
    let tool_results = items(&result)
        .filter(|m| m["role"] == "tool")
        .cloned()
        .collect::<Value>();
    assert_eq!(len(&tool_results), 1);
    assert!(has(
        &text(&tool_results[0]["contents"][0]["result"]).to_lowercase(),
        "skipped"
    ));
}

#[test]
fn test_sanitize_skips_abandoned_later_turn_reusing_completed_call_id() {
    fn call() -> Value {
        json!({
            "role": "assistant",
            "contents": [{
                "type": "function_call",
                "call_id": "reused",
                "name": "get_weather",
                "arguments": "{}",
            }],
        })
    }
    let messages = json!([
        {"role": "user", "contents": [{"type": "text", "text": "First"}]},
        call(),
        {"role": "tool", "contents": [function_result("reused", json!("sunny"))]},
        {"role": "user", "contents": [{"type": "text", "text": "Second"}]},
        call(),
        {"role": "user", "contents": [{"type": "text", "text": "Actually, never mind"}]},
    ]);
    let result = repair(&messages);
    assert_eq!(
        items(&result)
            .map(|msg| msg["role"].clone())
            .collect::<Value>(),
        json!([
            "user",
            "assistant",
            "tool",
            "user",
            "assistant",
            "tool",
            "user"
        ])
    );
    assert_eq!(result[2]["contents"][0]["result"], "sunny");
    assert!(has(
        &text(&result[5]["contents"][0]["result"]).to_lowercase(),
        "skipped"
    ));
}

#[test]
fn test_sanitize_pending_tool_does_not_skip_server_owned_approval_call() {
    let assistant_msg = json!({
        "role": "assistant",
        "contents": [{"type": "function_call", "call_id": "c1", "name": "get_weather", "arguments": "{}"}],
    });
    let user_msg =
        json!({"role": "user", "contents": [{"type": "text", "text": "Actually, never mind"}]});
    let result = repair(&json!([assistant_msg, user_msg]), set(&json!(["c1"])));
    assert_eq!(
        items(&result)
            .map(|msg| msg["role"].clone())
            .collect::<Value>(),
        json!(["assistant", "user"])
    );
    assert!(!is_filled(
        &items(&result)
            .filter(|msg| msg["role"] == "tool")
            .cloned()
            .collect::<Value>()
    ));
}

#[test]
fn test_sanitize_pending_tool_does_not_skip_current_resume_decision() {
    let function_call =
        json!({"type": "function_call", "call_id": "c1", "name": "get_weather", "arguments": "{}"});
    let assistant_msg = json!({"role": "assistant", "contents": [function_call]});
    let user_msg = json!({
        "role": "user",
        "contents": [{
            "type": "function_approval_response",
            "approved": true,
            "id": "c1",
            "function_call": function_call,
        }],
    });
    let result = repair(&json!([assistant_msg, user_msg]));
    assert_eq!(
        items(&result)
            .map(|msg| msg["role"].clone())
            .collect::<Value>(),
        json!(["assistant", "user"])
    );
    assert!(!is_filled(
        &items(&result)
            .filter(|msg| msg["role"] == "tool")
            .cloned()
            .collect::<Value>()
    ));
}

#[test]
fn test_sanitize_consecutive_assistant_tool_calls_closes_previous_call() {
    let first_assistant = json!({
        "role": "assistant",
        "contents": [{"type": "function_call", "call_id": "c1", "name": "get_weather", "arguments": "{}"}],
    });
    let second_assistant = json!({
        "role": "assistant",
        "contents": [{"type": "function_call", "call_id": "c2", "name": "get_time", "arguments": "{}"}],
    });
    let user_msg = json!({"role": "user", "contents": [{"type": "text", "text": "Continue"}]});
    let result = repair(&json!([first_assistant, second_assistant, user_msg]));
    let roles = items(&result)
        .map(|msg| msg["role"].clone())
        .collect::<Value>();
    assert_eq!(
        roles,
        json!(["assistant", "tool", "assistant", "tool", "user"])
    );
    assert_eq!(result[1]["contents"][0]["type"], "function_result");
    assert_eq!(result[1]["contents"][0]["call_id"], "c1");
    assert_eq!(result[3]["contents"][0]["type"], "function_result");
    assert_eq!(result[3]["contents"][0]["call_id"], "c2");
}

#[test]
fn test_sanitize_history_ending_with_tool_call_closes_pending_call() {
    let assistant_msg = json!({
        "role": "assistant",
        "contents": [
            {"type": "function_call", "call_id": "c1", "name": "get_weather", "arguments": "{}"},
            {"type": "function_call", "call_id": "c2", "name": "get_time", "arguments": "{}"},
            {"type": "function_call", "call_id": "c1", "name": "get_weather", "arguments": "{}"},
        ],
    });
    let result = repair(&json!([assistant_msg]));
    assert_eq!(
        items(&result)
            .map(|msg| msg["role"].clone())
            .collect::<Value>(),
        json!(["assistant", "tool", "tool"])
    );
    assert_eq!(
        json!([
            result[1]["contents"][0]["call_id"],
            result[2]["contents"][0]["call_id"]
        ]),
        json!(["c1", "c2"])
    );
    assert!(items(&slice(&result, 1..)).all(|msg| has(
        &text(&msg["contents"][0]["result"]).to_lowercase(),
        "skipped"
    )));
}

#[test]
fn test_sanitize_history_keeps_every_result_for_reused_call_id() {
    for call_ids in [
        json!(["shared", "shared", "shared"]),
        json!(["call-a", "call-b", "call-c"]),
    ] {
        let mut messages = json!([{
            "role": "assistant",
            "contents": items(call_ids).enumerate().map(|(n, call_id)| json!({
                "type": "function_call",
                "id": format!("occurrence-{n}"),
                "call_id": call_id,
                "name": format!("tool_{n}"),
                "arguments": "{}",
            })).collect::<Value>(),
        }]);
        extend(&mut messages, &items(call_ids).enumerate().map(|(n, call_id)| json!({"role": "tool", "contents": [function_result(text(call_id), format!("result-{n}").into())]})).collect::<Value>());
        push(
            &mut messages,
            json!({"role": "user", "contents": [{"type": "text", "text": "Thanks"}]}),
        );
        let result = repair(&messages);
        assert_eq!(
            items(&result)
                .map(|msg| msg["role"].clone())
                .collect::<Value>(),
            json!(["assistant", "tool", "tool", "tool", "user"])
        );
        assert_eq!(
            items(&result)
                .flat_map(|msg| items(&msg["contents"])
                    .filter(|content| content["type"] == "function_result"))
                .map(|content| content["result"].clone())
                .collect::<Value>(),
            json!(["result-0", "result-1", "result-2"])
        );
    }
}

#[test]
fn test_sanitize_history_drops_results_beyond_reused_call_id_occurrences() {
    let assistant_msg = json!({
        "role": "assistant",
        "contents": [
            {"type": "function_call", "call_id": "shared", "name": "tool_a", "arguments": "{}"},
            {"type": "function_call", "call_id": "shared", "name": "tool_b", "arguments": "{}"},
        ],
    });
    let tool_msgs = items(&range(3)).map(|n| json!({"role": "tool", "contents": [function_result("shared", format!("result-{n}"))]})).collect::<Value>();
    let result = repair(&chain(&[json!([assistant_msg]), &tool_msgs]));
    assert_eq!(
        items(&result)
            .flat_map(|msg| items(&msg["contents"])
                .filter(|content| content["type"] == "function_result"))
            .map(|content| content["result"].clone())
            .collect::<Value>(),
        json!(["result-0", "result-1"])
    );
}

#[test]
fn test_sanitize_tool_result_clears_pending_confirm() {
    let assistant_msg = json!({
        "role": "assistant",
        "contents": [{"type": "function_call", "call_id": "c1", "name": "tool_a", "arguments": "{}"}],
    });
    let tool_msg = json!({"role": "tool", "contents": [function_result("c1", json!("done"))]});
    let result = repair(&json!([assistant_msg, tool_msg]));
    assert_eq!(len(&result), 2);
    assert_eq!(result[1]["role"], "tool");
}

#[test]
fn test_sanitize_non_standard_role_resets_state() {
    let assistant_msg = json!({
        "role": "assistant",
        "contents": [{"type": "function_call", "call_id": "c1", "name": "get_weather", "arguments": "{}"}],
    });
    let system_msg =
        json!({"role": "system", "contents": [{"type": "text", "text": "System update"}]});
    let user_msg = json!({"role": "user", "contents": [{"type": "text", "text": "Continue"}]});
    let result = repair(&json!([assistant_msg, system_msg, user_msg]));
    let tool_results = items(&result)
        .filter(|m| m["role"] == "tool")
        .cloned()
        .collect::<Value>();
    assert_eq!(len(&tool_results), 1);
    assert_eq!(tool_results[0]["contents"][0]["call_id"], "c1");
}

#[test]
fn test_sanitize_json_confirm_changes_response() {
    let assistant_msg = json!({
        "role": "assistant",
        "contents": [
            {"type": "function_call", "call_id": "c1", "name": "tool_a", "arguments": "{}"},
            {
                "type": "function_call",
                "call_id": "c2",
                "name": "confirm_changes",
                "arguments": "{\"function_call_id\":\"c1\"}",
            },
        ],
    });
    let user_msg = json!({
        "role": "user",
        "contents": [{"type": "text", "text": dumps(&json!({"accepted": true}))}],
    });
    let result = repair(&json!([assistant_msg, user_msg]));
    assert!(len(&result) >= 1);
}
