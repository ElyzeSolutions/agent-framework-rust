//! `ChatCompletion/ChatMessageTests.cs`

use agent_framework_types::{Content, Message, Raw, Role};
use serde_json::{from_value, json};

use crate::support::is_saved;

/// As in Python, a space is between two texts.
#[test]
fn text_concats_all_text_content() {
    let message = Message::new(
        Role::ASSISTANT,
        vec![
            Content::data([1], "text/plain"),
            Content::text("text-1"),
            Content::function_call("c", "f", "{}"),
            Content::text("text-2"),
            Content::function_result("c", "result"),
        ],
    );
    assert_eq!(message.text(), "text-1 text-2");
    assert_eq!(Message::new(Role::USER, Vec::new()).text(), "");
}

#[test]
fn it_can_be_serialize_and_deserialized() {
    let more = |content: Content, key: &str| content.with_property(key, format!("{key}-value"));
    let arguments = json!({"key-1": "value", "key-2": 2})
        .as_object()
        .unwrap()
        .clone();
    let link = Content::uri("https://fake-random-test-host:123", Some("mime-type/2")).unwrap();
    let mut message = Message::new(
        Role::USER,
        vec![
            more(Content::text("content-1"), "metadata-key-1"),
            more(link, "metadata-key-2"),
            more(Content::data([1, 2, 3], "mime-type/3"), "metadata-key-3"),
            Content::text("content-4"),
            more(
                Content::function_call("id", "function", arguments),
                "metadata-key-5",
            ),
            more(
                Content::function_result("id", "function-result"),
                "metadata-key-6",
            ),
        ],
    )
    .with_author("Fred")
    .with_property("message-metadata", "message-value");
    message.raw = Raw::new("of the provider");
    let saved = json!({
        "type": "message",
        "role": "user",
        "author_name": "Fred",
        "additional_properties": {"message-metadata": "message-value"},
        "contents": [
            {"type": "text", "text": "content-1",
                "additional_properties": {"metadata-key-1": "metadata-key-1-value"}},
            {"type": "uri", "uri": "https://fake-random-test-host:123", "media_type": "mime-type/2",
                "additional_properties": {"metadata-key-2": "metadata-key-2-value"}},
            {"type": "data", "uri": "data:mime-type/3;base64,AQID", "media_type": "mime-type/3",
                "additional_properties": {"metadata-key-3": "metadata-key-3-value"}},
            {"type": "text", "text": "content-4", "additional_properties": {}},
            {"type": "function_call", "call_id": "id", "name": "function", "hosted": false,
                "arguments": {"key-1": "value", "key-2": 2},
                "additional_properties": {"metadata-key-5": "metadata-key-5-value"}},
            {"type": "function_result", "call_id": "id", "result": "function-result",
                "items": [{"type": "text", "text": "function-result", "additional_properties": {}}],
                "additional_properties": {"metadata-key-6": "metadata-key-6-value"}},
        ],
    });
    is_saved(&message, &saved);
}

#[test]
fn json_deserialization_known_payload() {
    let saved = json!({
        "type": "message",
        "role": "user",
        "contents": [{"type": "text", "text": "Hello", "additional_properties": {}}],
        "author_name": "TestUser",
        "message_id": "msg-123",
        "additional_properties": {"key": "val"},
    });
    let read: Message = from_value(saved).unwrap();
    assert_eq!(read.role, Role::USER);
    assert_eq!(read.author_name.as_deref(), Some("TestUser"));
    assert_eq!(read.message_id.as_deref(), Some("msg-123"));
    assert_eq!(read.contents, [Content::text("Hello")]);
    assert_eq!(read.additional_properties["key"], "val");
}
