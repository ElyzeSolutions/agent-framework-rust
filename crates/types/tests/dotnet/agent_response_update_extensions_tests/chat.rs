//! The answer of an agent in the form of a model, for a program that reads only that.

use agent_framework_types::{
    AgentResponse, AgentResponseUpdate, ChatResponse, ChatResponseUpdate, FinishReason, Message,
    Raw, UsageDetails,
};
use serde_json::json;

use crate::{DATE, map, token};

/// .NET gives back the first object. In Rust the way there and back loses nothing but the id of the conversation.
#[test]
fn as_chat_response_with_raw_representation_as_chat_response_returns_same_instance() {
    let original = ChatResponse {
        response_id: Some("original-response".into()),
        raw: Raw::new("raw"),
        ..ChatResponse::from(Message::assistant("Hello"))
    };
    let result = ChatResponse::from(AgentResponse::from(original.clone()));
    assert_eq!(result, original);
    assert_eq!(result.raw.get::<&str>(), Some(&"raw"));
}

#[test]
fn as_chat_response_without_raw_representation_creates_new_chat_response() {
    let response = AgentResponse {
        agent_id: Some("agent".into()),
        response_id: Some("test-response-id".into()),
        created_at: Some(DATE.into()),
        finish_reason: Some(FinishReason::CONTENT_FILTER),
        usage_details: Some(UsageDetails::new().with(UsageDetails::TOTAL, 50)),
        additional_properties: map(json!({"key": "value"})),
        continuation_token: Some(token()),
        ..AgentResponse::from(Message::assistant("Test message"))
    };
    let result = ChatResponse::from(response.clone());
    assert_eq!(result.response_id, response.response_id);
    assert_eq!(result.created_at, response.created_at);
    assert_eq!(result.finish_reason, response.finish_reason);
    assert_eq!(result.messages, response.messages);
    assert_eq!(result.usage_details, response.usage_details);
    let properties = &result.additional_properties;
    assert_eq!(properties, &response.additional_properties);
    assert_eq!(result.continuation_token, response.continuation_token);
    assert_eq!(result.conversation_id, None);
}

/// Through the form of an agent and back.
fn and_back(update: ChatResponseUpdate) -> ChatResponseUpdate {
    AgentResponseUpdate::from(update).into()
}

fn original() -> ChatResponseUpdate {
    ChatResponseUpdate {
        response_id: Some("original-update".into()),
        raw: Raw::new("raw"),
        ..ChatResponseUpdate::text_part("Hello")
    }
}

#[test]
fn as_chat_response_update_with_raw_representation_as_chat_response_update_returns_same_instance() {
    let result = and_back(original());
    assert_eq!(result, original());
    assert_eq!(result.raw.get::<&str>(), Some(&"raw"));
}

/// Nobody invents an id.
#[test]
fn as_chat_response_update_with_raw_representation_null_message_id_returns_raw_directly() {
    assert_eq!(and_back(original()).message_id, None);
}

#[test]
fn as_chat_response_update_with_raw_representation_existing_message_id_preserves_original() {
    let update = ChatResponseUpdate {
        message_id: Some("provider-message-id".into()),
        ..original()
    };
    let result = and_back(update);
    assert_eq!(result.message_id.as_deref(), Some("provider-message-id"));
}

#[test]
fn as_chat_response_update_without_raw_representation_creates_new_chat_response_update() {
    let update = AgentResponseUpdate {
        agent_id: Some("agent".into()),
        author_name: Some("TestAuthor".into()),
        response_id: Some("update-id".into()),
        message_id: Some("message-id".into()),
        created_at: Some(DATE.into()),
        finish_reason: Some(FinishReason::TOOL_CALLS),
        additional_properties: Some(map(json!({"key": "value"}))),
        continuation_token: Some(token()),
        ..AgentResponseUpdate::text_part("Test")
    };
    let result = ChatResponseUpdate::from(update.clone());
    assert_eq!(result.author_name, update.author_name);
    assert_eq!(result.response_id, update.response_id);
    assert_eq!(result.message_id, update.message_id);
    assert_eq!(result.created_at, update.created_at);
    assert_eq!(result.finish_reason, update.finish_reason);
    assert_eq!(result.role, update.role);
    assert_eq!(result.contents, update.contents);
    let properties = &result.additional_properties;
    assert_eq!(properties, &update.additional_properties);
    assert_eq!(result.continuation_token, update.continuation_token);
}

/// A stream of an agent becomes one of a model with `map`.
#[test]
fn as_chat_response_updates_async_converts_updates_async() {
    let parts = ["First", "Second"].map(AgentResponseUpdate::text_part);
    let results: Vec<_> = parts.into_iter().map(ChatResponseUpdate::from).collect();
    let expected = ["First", "Second"].map(ChatResponseUpdate::text_part);
    assert_eq!(results, expected);
}
