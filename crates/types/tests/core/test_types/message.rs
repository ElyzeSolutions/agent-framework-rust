//! Messages, and lists of contents as input.

use agent_framework_types::{
    ChatResponse, ChatResponseUpdate, Content, Message, Role, TextContent,
};
use serde_json::{Value, json};

use super::{object, read};

fn read_message(json: Value) -> Message {
    serde_json::from_value(json).unwrap()
}

fn types(message: &Message) -> Vec<&str> {
    message.contents.iter().map(Content::type_name).collect()
}

#[test]
fn test_chat_message_text() {
    let message = Message::new(Role::USER, vec!["Hello, how are you?".into()]);
    assert_eq!(message.role, "user");
    assert_eq!(types(&message), ["text"]);
    assert_eq!(message.contents[0].as_text(), Some("Hello, how are you?"));
    assert_eq!(message.text(), "Hello, how are you?");
}

#[test]
fn test_chat_message_with_single_string_contents() {
    let text = "Hello, how are you?";
    for message in [
        Message::user(text),
        Message::from(text),
        read_message(json!({"role": "user", "contents": text})),
    ] {
        assert_eq!(types(&message), ["text"]);
        assert_eq!(message.text(), text);
    }
}

#[test]
fn test_chat_message_with_empty_string_contents() {
    for message in [
        Message::user(""),
        read_message(json!({"role": "user", "contents": ""})),
    ] {
        assert_eq!(message.contents.len(), 1);
        assert_eq!(message.text(), "");
    }
}

#[test]
fn test_chat_message_contents() {
    let contents = vec![
        Content::text("Hello, how are you?"),
        Content::text("I'm fine, thank you!"),
    ];
    let message = Message::new(Role::USER, contents);
    assert_eq!(message.role, "user");
    assert_eq!(types(&message), ["text", "text"]);
    assert_eq!(message.contents[0].as_text(), Some("Hello, how are you?"));
    assert_eq!(message.contents[1].as_text(), Some("I'm fine, thank you!"));
    assert_eq!(message.text(), "Hello, how are you? I'm fine, thank you!");
}

#[test]
fn test_chat_message_with_chatrole_instance() {
    let message = Message::new("user".into(), vec!["hi".into()]);
    assert_eq!(message.role, Role::USER);
    assert_eq!(message.text(), "hi");
}

#[test]
fn test_message_and_response_text_with_text_content_missing_text() {
    let empty = || vec![Content::from(TextContent::default())];
    let message = Message::new(Role::ASSISTANT, empty());
    assert_eq!(message.text(), "");
    assert_eq!(ChatResponse::new(vec![message]).text(), "");
    assert_eq!(ChatResponseUpdate::new(empty()).text(), "");
}

#[test]
fn test_chat_message_from_dict_with_mixed_content() {
    let message = read_message(json!({
        "role": "assistant",
        "contents": [
            {"type": "text", "text": "Hello"},
            {"type": "function_call", "call_id": "call1", "name": "func", "arguments": {"arg": "val"}},
            {"type": "function_result", "call_id": "call1", "result": "success"},
        ],
    }));
    assert_eq!(
        types(&message),
        ["text", "function_call", "function_result"]
    );
    let data = serde_json::to_value(&message).unwrap();
    assert_eq!(data["contents"].as_array().unwrap().len(), 3);
}

#[test]
fn test_chat_message_complex_content_serialization() {
    let contents = vec![
        Content::text("Hello"),
        Content::function_call("call1", "func", object(json!({"arg": "val"}))),
        Content::function_result("call1", "success"),
    ];
    let message = Message::new(Role::ASSISTANT, contents);
    let data = serde_json::to_value(&message).unwrap();
    assert_eq!(data["contents"].as_array().unwrap().len(), 3);
    assert_eq!(data["contents"][0]["type"], "text");
    assert_eq!(data["contents"][1]["type"], "function_call");
    assert_eq!(data["contents"][2]["type"], "function_result");
    assert_eq!(read_message(data), message);
}

#[test]
fn test_message_roundtrip_preserves_compaction_annotation_dict() {
    let group = json!({"id": "group_1", "kind": "assistant_text", "index": 1,
        "has_reasoning": false, "token_count": 42});
    let message = Message::assistant("Hello").with_property("_group", group.clone());
    let restored = read_message(serde_json::to_value(&message).unwrap());
    assert_eq!(restored.additional_properties["_group"], group);
}

/// In Python the message can hold the bytes themselves. JSON has them in the address.
#[test]
fn test_message_from_dict_keeps_data_content_metadata() {
    let message = read_message(json!({
        "role": "user",
        "contents": [{"type": "data", "uri": "data:text/plain;base64,aGVsbG8=", "media_type": "text/plain",
            "additional_properties": {"origin": "upload"}}],
    }));
    let content = &message.contents[0];
    assert_eq!(content.bytes().unwrap(), Some(b"hello".to_vec()));
    assert_eq!(
        content.additional_properties,
        object(json!({"origin": "upload"}))
    );
}

#[test]
fn test_parse_content_list_with_content_objects() {
    let content = Content::text("hello").with_property("k", "v");
    let list = Value::Array(vec![Value::Object(content.to_json())]);
    assert_eq!(Content::list_from_json(list).unwrap(), [content]);
}

#[test]
fn test_parse_content_list_with_dicts() {
    let list = Content::list_from_json(json!([{"type": "text", "text": "hello"}])).unwrap();
    assert_eq!(list, [Content::text("hello")]);
}

#[test]
fn test_parse_content_list_with_single_string() {
    let list = Content::list_from_json(json!("hello")).unwrap();
    assert_eq!(list, [Content::text("hello")]);
}

#[test]
fn test_parse_content_list_with_mixed_content_and_dict() {
    let list = json!(["hello", null, {"type": "text", "text": "world"}]);
    let list = Content::list_from_json(list).unwrap();
    assert_eq!(
        list,
        [
            Content::text("hello"),
            read(json!({"type": "text", "text": "world"}))
        ]
    );
}
