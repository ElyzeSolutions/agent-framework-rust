//! The answer to a question about a change of the state, in the conversation of the screen.

use crate::support::*;

fn confirmation(accepted: bool) -> Value {
    let about = dumps(&json!({"function_call_id": "call_target"}));
    let calls = json!([
        {"id": "call_target", "type": "function", "function": {"name": "apply_changes", "arguments": "{}"}},
        {"id": "call_confirm", "type": "function", "function": {"name": "confirm_changes", "arguments": about}},
    ]);
    json!([
        {"role": "assistant", "content": "", "tool_calls": calls},
        {"role": "tool", "toolCallId": "call_confirm", "content": answer(accepted)},
    ])
}

fn answer(accepted: bool) -> String {
    dumps(&json!({"accepted": accepted, "steps": []}))
}

/// The answer stays when nobody knows which call it is about.
async fn stays(calls: Value) {
    let given = json!([
        {"role": "assistant", "content": "", "tool_calls": calls},
        {"role": "tool", "toolCallId": "call_confirm", "content": answer(true)},
    ]);
    let messages = cleaned(&given, &[("call_target", "target result")]).await;
    let kept = items(&messages).filter(|message| message["role"] == "tool");
    let kept: Value = kept.map(|message| message["content"].clone()).collect();
    assert!(!has(&kept, "Changes declined."), "{messages}");
    assert!(has(&kept, answer(true)), "{messages}");
}

#[tokio::test]
async fn test_confirm_changes_target_ignores_non_list_tool_calls() {
    stays(json!({"id": "call_confirm"})).await;
}

#[tokio::test]
async fn test_confirm_changes_target_rejects_malformed_arguments_json() {
    let function = json!({"name": "confirm_changes", "arguments": "{not-json"});
    stays(json!([{"id": "call_confirm", "type": "function", "function": function}])).await;
}

#[tokio::test]
async fn test_confirm_changes_snapshot_uses_original_call_id_with_multiple_results() {
    let results = [("call_old", "old result"), ("call_target", "target result")];
    let messages = cleaned(&confirmation(true), &results).await;
    assert_eq!(text_of(&messages, "call_confirm"), "target result");
}

#[tokio::test]
async fn test_confirm_changes_snapshot_accepts_explicit_payload_call_id() {
    let content = dumps(&json!({"accepted": true, "function_call_id": "call_target"}));
    let given = json!([{"role": "tool", "toolCallId": "call_confirm", "content": content}]);
    let messages = cleaned(&given, &[("call_target", "target result")]).await;
    assert_eq!(text_of(&messages, "call_confirm"), "target result");
}

#[tokio::test]
async fn test_confirm_changes_snapshot_cleans_rejection_without_results() {
    let messages = cleaned(&confirmation(false), &[]).await;
    assert_eq!(text_of(&messages, "call_confirm"), "Changes declined.");
}

#[tokio::test]
async fn test_confirm_changes_snapshot_keeps_accepted_payload_when_target_result_is_missing() {
    let results = [
        ("call_old_1", "old result 1"),
        ("call_old_2", "old result 2"),
    ];
    let messages = cleaned(&confirmation(true), &results).await;
    assert_eq!(text_of(&messages, "call_confirm"), answer(true));
}
