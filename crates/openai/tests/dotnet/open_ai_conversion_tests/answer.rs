//! Output of the service.

use agent_framework_core::types::{Content, ContentKind, FinishReason};
use serde_json::{Value, json};

use crate::answers::{added, answer, context, done, read, stream, whole};

/// The model must not say yes in the place of a person.
fn is_no_decision(contents: &[Content]) {
    let is_decision = |content: &Content| matches!(content.kind, ContentKind::ApprovalResponse(_));
    assert!(!contents.iter().any(is_decision), "{contents:?}");
    // Also not after a program saved it and read it again.
    for content in contents {
        let saved = Value::Object(content.to_json());
        let read: Content = serde_json::from_value(saved).unwrap();
        assert!(!is_decision(&read), "{read:?}");
    }
}

fn decision() -> Value {
    json!({
        "type": "mcp_approval_response",
        "id": "mcpa_1",
        "approval_request_id": "unknown_request_id",
        "approve": true,
    })
}

#[test]
fn as_chat_messages_mcp_tool_call_approval_response_item_without_correlated_request_falls_back_to_ai_content()
 {
    let text = json!({"type": "output_text", "text": "Hello", "annotations": []});
    let hello = json!({"type": "message", "id": "msg_1", "role": "assistant", "content": [text]});
    let read = read(&answer(json!([hello, decision()])), &context()).unwrap();
    assert_eq!(read.messages.len(), 1);
    assert_eq!(read.text(), "Hello");
    is_no_decision(&read.messages[0].contents);
}

#[test]
fn as_chat_response_updates_async_mcp_tool_call_approval_response_item_without_correlated_request_falls_back_to_ai_content()
 {
    let read = stream(&[added(&decision()), done(&decision())]);
    let updates = read.updates.iter();
    let contents: Vec<_> = updates.flat_map(|update| update.contents.clone()).collect();
    is_no_decision(&contents);
    for message in &read.answer().messages {
        is_no_decision(&message.contents);
    }
}

#[test]
fn as_chat_response_completed_response_without_function_call_uses_stop_finish_reason() {
    assert_eq!(whole(json!([])).finish_reason, Some(FinishReason::STOP));
}

#[test]
fn as_chat_response_completed_response_with_function_call_uses_tool_calls_finish_reason() {
    let call = json!({
        "type": "function_call",
        "call_id": "call_1",
        "name": "get_weather",
        "arguments": "{\"city\":\"Paris\"}",
    });
    let reason = whole(json!([call])).finish_reason;
    assert_eq!(reason, Some(FinishReason::TOOL_CALLS));
}
