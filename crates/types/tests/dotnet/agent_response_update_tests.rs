use agent_framework_types::{
    AgentResponseUpdate, ChatResponseUpdate, Content, FinishReason, Raw, Role,
};
use serde_json::json;

use crate::{DATE, map, picture, token};

#[test]
fn constructor_with_chat_response_update_roundtrips() {
    let chat = ChatResponseUpdate {
        additional_properties: Some(map(json!({}))),
        author_name: Some("author".into()),
        conversation_id: Some("conversationId".into()),
        created_at: Some(DATE.into()),
        finish_reason: Some(FinishReason::LENGTH),
        message_id: Some("messageId".into()),
        model: Some("modelId".into()),
        raw: Raw::new("raw"),
        response_id: Some("responseId".into()),
        continuation_token: Some(token()),
        ..ChatResponseUpdate::text_part("hello")
    };
    let update = AgentResponseUpdate::from(chat.clone());
    assert_eq!(update.additional_properties, chat.additional_properties);
    assert_eq!(update.author_name, chat.author_name);
    assert_eq!(update.contents, chat.contents);
    assert_eq!(update.created_at, chat.created_at);
    assert_eq!(update.finish_reason, chat.finish_reason);
    assert_eq!(update.message_id, chat.message_id);
    assert_eq!(update.model, chat.model);
    assert_eq!(update.raw.get::<&str>(), Some(&"raw"));
    assert_eq!(update.response_id, chat.response_id);
    assert_eq!(update.role, Some(Role::ASSISTANT));
    assert_eq!(update.continuation_token, Some(token()));
}

#[test]
fn json_serialization_roundtrips() {
    let original = AgentResponseUpdate {
        author_name: Some("author".into()),
        role: Some(Role::ASSISTANT),
        raw: Raw::new("raw"),
        response_id: Some("id".into()),
        message_id: Some("messageid".into()),
        created_at: Some(DATE.into()),
        additional_properties: Some(map(json!({"key": "value"}))),
        continuation_token: Some(token()),
        ..AgentResponseUpdate::new(vec![
            Content::text("text-1"),
            picture(),
            Content::function_call("callId1", "fc1", "{}"),
            Content::data("data", "text/plain"),
            Content::text("text-2"),
        ])
    };
    let json = serde_json::to_string(&original).unwrap();
    let result: AgentResponseUpdate = serde_json::from_str(&json).unwrap();
    let kinds: Vec<_> = result.contents.iter().map(Content::type_name).collect();
    assert_eq!(kinds, ["text", "data", "function_call", "data", "text"]);
    assert_eq!(result, original);
    assert!(result.raw.is_empty());
}

#[test]
fn text_get_uses_all_text_content() {
    let mut update = AgentResponseUpdate {
        role: Some(Role::USER),
        ..AgentResponseUpdate::new(vec![
            picture(),
            picture(),
            Content::function_call("callId1", "fc1", "{}"),
            Content::text("text-1"),
            Content::text("text-2"),
            Content::function_result("callId1", "result"),
        ])
    };
    assert_eq!(update.text(), "text-1text-2");
    assert_eq!(update.to_string(), "text-1text-2");
    update.contents[3] = Content::text("text-3");
    assert_eq!(update.text(), "text-3text-2");
    assert_eq!(update.to_string(), "text-3text-2");
}
