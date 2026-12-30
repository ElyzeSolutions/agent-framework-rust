//! Copies: `clone` shares the object of the provider, `detached` drops it.

use std::fmt::Debug;

use agent_framework_types::{
    AgentResponse, AgentResponseUpdate, ChatResponse, ChatResponseUpdate, Content, Message, Raw,
};
use serde_json::json;

use crate::logs::logs_of;

/// An object of a provider that nobody can copy.
#[derive(Debug)]
struct NonCopyable;

/// Both hold the same object, not two equal ones.
fn assert_shared(left: &Raw, right: &Raw) {
    let (left, right) = (
        left.get::<Box<NonCopyable>>(),
        right.get::<Box<NonCopyable>>(),
    );
    assert!(std::ptr::eq(left.unwrap(), right.unwrap()));
}

fn raw() -> Raw {
    Raw::new(Box::new(NonCopyable))
}

#[test]
fn test_content_deepcopy_discards_raw_representation() {
    let mut inner = Content::text("inner");
    inner.raw = raw();
    let mut content = Content::function_result("c", vec![inner]).with_property("key", "value");
    content.raw = raw();

    let (mut copy, logs) = logs_of(|| content.detached());
    assert_eq!(copy, content);
    // One line for the content, and one for the content inside.
    assert_eq!(logs.len(), 2, "{logs:?}");
    for line in logs {
        assert!(line.starts_with("DEBUG"), "{line}");
        assert!(
            line.contains("does not hold the value of the provider"),
            "{line}"
        );
    }
    assert!(copy.raw.is_empty());
    let inner = &copy.as_function_result().unwrap().items.as_ref().unwrap()[0];
    assert!(inner.raw.is_empty());

    copy.additional_properties["key"] = json!("other");
    assert_eq!(content.additional_properties["key"], "value");
    assert_eq!(content.raw.len(), 1);
}

#[test]
fn test_content_shallow_copy_preserves_raw_representation() {
    let mut content = Content::text("hello");
    content.raw = raw();
    assert_shared(&content.clone().raw, &content.raw);
}

#[test]
fn test_message_deepcopy_preserves_raw_representation() {
    let mut message = Message::assistant("hello");
    message.raw = raw();
    let mut copy = message.clone();
    assert_eq!(copy.text(), "hello");
    assert_shared(&copy.raw, &message.raw);
    copy.contents.clear();
    assert_eq!(message.contents.len(), 1);
}

#[test]
fn test_agent_response_deepcopy_preserves_raw_representation() {
    let mut response = AgentResponse::new(vec![Message::assistant("test")]);
    response.raw = raw();
    let mut copy = response.clone();
    assert_eq!(copy.text(), "test");
    assert_shared(&copy.raw, &response.raw);
    copy.messages.clear();
    assert_eq!(response.messages.len(), 1);
}

#[test]
fn test_chat_response_deepcopy_preserves_raw_representation() {
    let mut response = ChatResponse::new(vec![Message::assistant("test")]);
    response.raw = raw();
    let mut copy = response.clone();
    assert_eq!(copy.text(), "test");
    assert_shared(&copy.raw, &response.raw);
    copy.messages.clear();
    assert_eq!(response.messages.len(), 1);
}

#[test]
fn test_chat_response_update_deepcopy_preserves_raw_representation() {
    let mut update = ChatResponseUpdate::text_part("hello");
    update.raw = raw();
    let mut copy = update.clone();
    assert_eq!(copy.text(), "hello");
    assert_shared(&copy.raw, &update.raw);
    copy.contents.clear();
    assert_eq!(update.contents.len(), 1);
}

#[test]
fn test_agent_response_update_deepcopy_preserves_raw_representation() {
    let mut update = AgentResponseUpdate::text_part("hello");
    update.raw = raw();
    let mut copy = update.clone();
    assert_eq!(copy.text(), "hello");
    assert_shared(&copy.raw, &update.raw);
    copy.contents.clear();
    assert_eq!(update.contents.len(), 1);
}

#[test]
fn test_nested_deepcopy_preserves_raw_representation() {
    let mut message = Message::assistant("hello");
    message.raw = raw();
    let mut response = AgentResponse::new(vec![message]);
    response.raw = raw();
    let copy = response.clone();
    assert_shared(&copy.raw, &response.raw);
    assert_shared(&copy.messages[0].raw, &response.messages[0].raw);
    assert_eq!(copy.text(), "hello");
}

#[test]
fn test_content_deepcopy_does_not_log_for_empty_shallow_copy_fields() {
    let content = Content::text("hello").with_property("key", "value");
    let (mut copy, logs) = logs_of(|| content.detached());
    assert!(copy.raw.is_empty());
    assert_eq!(copy.additional_properties["key"], "value");
    assert_eq!(logs, [""; 0]);
    copy.additional_properties.clear();
    assert_eq!(content.additional_properties["key"], "value");
}

#[test]
fn test_chat_response_deepcopy_deep_copies_additional_properties() {
    let mut response = ChatResponse::new(vec![Message::assistant("test")]);
    let properties = &mut response.additional_properties;
    properties.insert("key".into(), json!([1, 2, 3]));
    let mut copy = response.clone();
    assert_eq!(copy.additional_properties["key"], json!([1, 2, 3]));
    copy.additional_properties["key"][0] = json!(9);
    assert_eq!(response.additional_properties["key"], json!([1, 2, 3]));
}
