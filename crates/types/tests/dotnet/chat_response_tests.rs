//! `ChatCompletion/ChatResponseTests.cs`

use agent_framework_types::{
    ChatResponse, ContinuationToken, FinishReason, Message, Role, UsageDetails,
};
use serde_json::{Value, from_value, json, to_value};

fn token() -> ContinuationToken {
    ContinuationToken(json!({"response_id": "next"}).as_object().unwrap().clone())
}

/// As in Python, the properties of the answer are not written.
#[test]
fn json_serialization_roundtrips() {
    let mut original = ChatResponse {
        response_id: Some("id".to_owned()),
        model: Some("modelId".to_owned()),
        conversation_id: Some("conv123".to_owned()),
        created_at: Some("2024-02-03T04:05:06Z".to_owned()),
        finish_reason: Some(FinishReason::CONTENT_FILTER),
        usage_details: Some(UsageDetails::new().with(UsageDetails::TOTAL, 3)),
        continuation_token: Some(token()),
        ..ChatResponse::new(vec![Message::assistant("the message")])
    };
    original
        .additional_properties
        .insert("key".to_owned(), "value".into());
    let saved = to_value(&original).unwrap();
    let read: ChatResponse = from_value(saved).unwrap();
    assert!(read.additional_properties.is_empty());
    original.additional_properties.clear();
    assert_eq!(read, original);
}

fn saved() -> Value {
    json!({
        "type": "chat_response",
        "messages": [{"type": "message", "role": "assistant",
            "contents": [{"type": "text", "text": "the message", "additional_properties": {}}],
            "additional_properties": {}}],
        "response_id": "id",
        "model": "modelId",
        "conversation_id": "conv123",
        "created_at": "2024-02-03T04:05:06Z",
        "finish_reason": "content_filter",
        "usage_details": {"input_token_count": 1, "output_token_count": 2, "total_token_count": 3},
        "continuation_token": {"response_id": "next"},
    })
}

#[test]
fn json_deserialization_known_payload() {
    let read: ChatResponse = from_value(saved()).unwrap();
    assert_eq!(read.messages.len(), 1);
    assert_eq!(read.messages[0].role, Role::ASSISTANT);
    assert_eq!(read.text(), "the message");
    assert_eq!(read.response_id.as_deref(), Some("id"));
    assert_eq!(read.model.as_deref(), Some("modelId"));
    assert_eq!(read.conversation_id.as_deref(), Some("conv123"));
    assert_eq!(read.created_at.as_deref(), Some("2024-02-03T04:05:06Z"));
    assert_eq!(read.finish_reason, Some(FinishReason::CONTENT_FILTER));
    let usage = read.usage_details.unwrap();
    assert_eq!(usage.get(UsageDetails::OUTPUT), Some(2));
    assert_eq!(read.continuation_token, Some(token()));
}
