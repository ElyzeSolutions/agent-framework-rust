//! Messages that a model service would refuse.

use crate::support::*;

fn function_call(name: &str, call_id: &str, arguments: &str) -> Value {
    call(name, call_id, arguments)
}

fn with_role(messages: &Value, role: &str) -> Value {
    let messages = items(messages).filter(|message| message["role"] == role);
    messages.cloned().collect()
}

fn names_in(messages: &Value) -> Value {
    let calls = of_type(&contents_in(messages), "function_call");
    each(&calls, "name")
}

#[test]
fn test_sanitize_tool_history_filters_out_confirm_changes_only_message() {
    let messages = json!([
        {"role": "assistant", "contents": [function_call("confirm_changes", "call_confirm_123", r#"{"changes": "test"}"#)]},
        {"role": "user", "contents": [{"type": "text", "text": r#"{"accepted": true}"#}]},
    ]);
    let repaired = repair(&messages);
    assert_eq!(with_role(&repaired, "assistant"), json!([]));
    assert_eq!(with_role(&repaired, "tool"), json!([]));
}

#[test]
fn test_deduplicate_messages_prefers_non_empty_tool_results() {
    let messages = json!([
        {"role": "tool", "contents": [function_result("call1", "")]},
        {"role": "tool", "contents": [function_result("call1", "result data")]},
    ]);
    let messages = without_repeats(&messages);
    assert_eq!(len(&messages), 1);
    assert_eq!(messages[0]["contents"][0]["result"], "result data");
}

#[test]
fn test_sanitize_tool_history_filters_confirm_changes_keeps_other_tools() {
    let messages = json!([
        {"role": "user", "contents": [{"type": "text", "text": "What time is it?"}]},
        {"role": "assistant", "contents": [
            function_call("get_datetime", "call_1", "{}"),
            function_call("confirm_changes", "call_c1", "{}"),
        ]},
        {"role": "tool", "contents": [function_result("call_1", "2024-01-01 12:00:00")]},
        {"role": "user", "contents": [{"type": "text", "text": "What's the date?"}]},
    ]);
    let repaired = repair(&messages);
    assert_eq!(len(&with_role(&repaired, "assistant")), 1);
    assert_eq!(names_in(&repaired), json!(["get_datetime"]));
    let results = with_role(&repaired, "tool");
    assert_eq!(len(&results), 1);
    assert_eq!(results[0]["contents"][0]["call_id"], "call_1");
}

#[test]
fn test_sanitize_tool_history_filters_confirm_changes_from_assistant_messages() {
    let steps = r#"{"steps": [{"description": "Step 1"}, {"description": "Step 2"}]}"#;
    let confirm = format!(r#"{{"function_arguments": {steps}}}"#);
    let approved = r#"{"steps": [{"description": "Step 1"}]}"#;
    let response = json!({
        "type": "function_approval_response",
        "approved": true,
        "id": "call_1",
        "function_call": function_call("generate_task_steps", "call_1", approved),
    });
    let messages = json!([
        {"role": "user", "contents": [{"type": "text", "text": "Build a robot"}]},
        {"role": "assistant", "contents": [
            function_call("generate_task_steps", "call_1", steps),
            function_call("confirm_changes", "call_c1", &confirm),
        ]},
        {"role": "user", "contents": [response]},
    ]);
    let repaired = repair(&messages);
    assert_eq!(
        names_in(&with_role(&repaired, "assistant")),
        json!(["generate_task_steps"])
    );
    let ids = each(&contents_in(&with_role(&repaired, "tool")), "call_id");
    assert!(!has(&ids, "call_c1"));
}

fn time_question(call_id: &str) -> Value {
    let function = json!({"name": "get_datetime", "arguments": "{}"});
    json!([
        {"role": "user", "content": "What time is it?", "id": "msg_1"},
        {"role": "assistant", "content": "", "id": "msg_2", "tool_calls": [{"id": call_id, "type": "function", "function": function}]},
        {"role": "tool", "content": dumps(&json!({"accepted": true})), "toolCallId": call_id, "id": "msg_3"},
    ])
}

#[tokio::test]
async fn test_clean_resolved_approvals_from_snapshot() {
    let messages = cleaned(
        &time_question("call_123"),
        &[("call_123", "2024-01-01 12:00:00")],
    )
    .await;
    assert_eq!(messages[2]["content"], "2024-01-01 12:00:00");
}

#[tokio::test]
async fn test_clean_resolved_approvals_from_snapshot_no_approvals() {
    let messages = json!([
        {"role": "user", "content": "Hello", "id": "msg_1"},
        {"role": "assistant", "content": "Hi there", "id": "msg_2"},
    ]);
    let snapshot = cleaned(&messages, &[]).await;
    assert_eq!(slice(&snapshot, ..2), messages);
}

#[tokio::test]
async fn test_cleaned_snapshot_prevents_approval_reprocessing() {
    let mut messages = cleaned(
        &time_question("call_789"),
        &[("call_789", "2024-01-01 12:00:00")],
    )
    .await;
    assert_eq!(messages[2]["content"], "2024-01-01 12:00:00");
    extend(
        &mut messages,
        &json!([
            {"role": "assistant", "content": "It is 12:00 PM.", "id": "msg_4"},
            {"role": "user", "content": "Thanks!", "id": "msg_5"},
        ]),
    );
    let contents = contents_in(&read_repaired(&messages));
    assert_eq!(of_type(&contents, "function_approval_response"), json!([]));
}
