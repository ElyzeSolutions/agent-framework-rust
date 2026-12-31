//! `ChatCompletion/ChatResponseUpdateTests.cs`

use agent_framework_types::{ChatResponseUpdate, Content, ContinuationToken, FinishReason, Role};
use serde_json::{from_value, json, to_value};

fn mixed() -> Vec<Content> {
    vec![
        Content::text("text-1"),
        Content::uri("http://localhost/image", Some("image/png")).unwrap(),
        Content::function_call("callId1", "fc1", "{}"),
        Content::data(b"data", "text/plain"),
        Content::text("text-2"),
    ]
}

fn token() -> ContinuationToken {
    ContinuationToken(json!({"response_id": "next"}).as_object().unwrap().clone())
}

#[test]
fn text_get_uses_all_text_content() {
    assert_eq!(ChatResponseUpdate::new(mixed()).text(), "text-1text-2");
    assert_eq!(ChatResponseUpdate::new(Vec::new()).text(), "");
}

#[test]
fn json_serialization_roundtrips() {
    let mut original = ChatResponseUpdate {
        author_name: Some("author".to_owned()),
        role: Some(Role::ASSISTANT),
        message_id: Some("messageid".to_owned()),
        response_id: Some("id".to_owned()),
        conversation_id: Some("conversationid".to_owned()),
        created_at: Some("2022-01-01T00:00:00Z".to_owned()),
        model: Some("model".to_owned()),
        finish_reason: Some(FinishReason::CONTENT_FILTER),
        continuation_token: Some(token()),
        ..ChatResponseUpdate::new(mixed())
    };
    original
        .additional_properties
        .get_or_insert_default()
        .insert("key".to_owned(), "value".into());
    let read: ChatResponseUpdate = from_value(to_value(&original).unwrap()).unwrap();
    assert_eq!(read, original);
    let kinds: Vec<_> = read.contents.iter().map(Content::type_name).collect();
    assert_eq!(kinds, ["text", "uri", "function_call", "data", "text"]);
}

#[test]
fn json_deserialization_known_payload() {
    let saved = json!({
        "type": "chat_response_update",
        "contents": [{"type": "text", "text": "partial response", "additional_properties": {}}],
        "role": "assistant",
        "author_name": "Assistant",
        "response_id": "resp-123",
        "message_id": "msg-123",
        "conversation_id": "conv-123",
        "model": "gpt-4",
        "created_at": "2024-01-15T10:30:00Z",
        "finish_reason": "stop",
        "continuation_token": {"response_id": "next"},
        "additional_properties": {"key": "val"},
    });
    let read: ChatResponseUpdate = from_value(saved).unwrap();
    assert_eq!(read.text(), "partial response");
    assert_eq!(read.role, Some(Role::ASSISTANT));
    assert_eq!(read.author_name.as_deref(), Some("Assistant"));
    assert_eq!(read.response_id.as_deref(), Some("resp-123"));
    assert_eq!(read.message_id.as_deref(), Some("msg-123"));
    assert_eq!(read.conversation_id.as_deref(), Some("conv-123"));
    assert_eq!(read.model.as_deref(), Some("gpt-4"));
    assert_eq!(read.created_at.as_deref(), Some("2024-01-15T10:30:00Z"));
    assert_eq!(read.finish_reason, Some(FinishReason::STOP));
    assert_eq!(read.continuation_token, Some(token()));
    assert_eq!(read.additional_properties.unwrap()["key"], "val");
}
